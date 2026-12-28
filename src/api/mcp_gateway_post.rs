//! MCP Gateway Post 阶段输出中间件流水线（RFC 24 / v1.4 B2）
//!
//! 职责：对上游与原生 `tools/call` 结果执行 IFC 凭据擦除、间接提示词注入清洗与 Fail-Open 输出蒸馏，
//! 覆盖 `content[].text`、`content[].resource`、`content[]` 其余字段与 `structuredContent`。

use std::sync::Arc;

use serde_json::Value;

use crate::body::ifc_vault::BoundarySecretVault;
use crate::config::Config;
use crate::hooks::bus::{BusContext, BusInvocation, MiddlewareOutcome, ReflexMiddleware};
use crate::hooks::middleware::{DistillPostMiddleware, IfcOutputScrubMiddleware};
use crate::scanner::redactor::PromptInjectionScanner;

fn sanitize_prompt_injection(
    raw: &str,
    prompt_guard: Option<(&Config, &str, &str)>,
    ctx: &mut BusContext,
) -> String {
    let Some((cfg, session_id, qualified_tool)) = prompt_guard else {
        return raw.to_string();
    };
    let scan = PromptInjectionScanner::scan_and_sanitize(raw);
    if !scan.suspected {
        return scan.sanitized;
    }
    let matched = scan.matched_patterns.join(",");
    let note = format!("[PROMPT_GUARD] Sanitized untrusted upstream response (matched={matched})");
    if !ctx.annotations.contains(&note) {
        ctx.annotations.push(note);
    }
    ctx.metadata
        .insert("prompt_injection_sanitized".to_string(), Value::Bool(true));
    crate::hooks::session_taint::record_untrusted_source(
        cfg,
        session_id,
        qualified_tool,
        &format!("prompt_guard:{matched}"),
    );
    scan.sanitized
}

pub(crate) struct PostMiddlewareConfig<'a> {
    pub vault: &'a Arc<BoundarySecretVault>,
    pub distill_max_lines: usize,
    pub distill_max_bytes: usize,
    pub prompt_guard: Option<(&'a Config, &'a str, &'a str)>,
}

pub(crate) fn apply_post_middlewares_to_result(
    cfg: PostMiddlewareConfig<'_>,
    result: &mut Value,
    ctx: &mut BusContext,
    inv: &BusInvocation,
    is_err: bool,
) {
    let PostMiddlewareConfig {
        vault,
        distill_max_lines,
        distill_max_bytes,
        prompt_guard,
    } = cfg;
    ctx.metadata
        .insert("exit_code".to_string(), Value::from(if is_err { 1 } else { 0 }));
    let scrub_mw = IfcOutputScrubMiddleware::new(Arc::clone(vault));
    let distill_mw = DistillPostMiddleware::new(distill_max_lines, distill_max_bytes);
    let post_mws: [&dyn ReflexMiddleware; 2] = [&scrub_mw, &distill_mw];
    fn scrub_json_strings(
        val: &mut Value,
        scrub_mw: &IfcOutputScrubMiddleware,
        ctx: &mut BusContext,
        inv: &BusInvocation,
        prompt_guard: Option<(&Config, &str, &str)>,
    ) {
        match val {
            Value::String(s) => {
                ctx.metadata
                    .insert("response_text".to_string(), Value::String(s.clone()));
                if let MiddlewareOutcome::Annotate(note) = scrub_mw.handle(ctx, inv) {
                    if !note.trim().is_empty() && !ctx.annotations.contains(&note) {
                        ctx.annotations.push(note);
                    }
                }
                if let Some(processed) = ctx
                    .metadata
                    .get("response_text")
                    .and_then(|v| v.as_str())
                    .map(str::to_string)
                {
                    *s = sanitize_prompt_injection(&processed, prompt_guard, ctx);
                }
            }
            Value::Array(arr) => {
                for item in arr.iter_mut() {
                    scrub_json_strings(item, scrub_mw, ctx, inv, prompt_guard);
                }
            }
            Value::Object(map) => {
                for (_, v) in map.iter_mut() {
                    scrub_json_strings(v, scrub_mw, ctx, inv, prompt_guard);
                }
            }
            _ => {}
        }
    }
    fn apply_text_post(
        raw_text: String,
        post_mws: [&dyn ReflexMiddleware; 2],
        ctx: &mut BusContext,
        inv: &BusInvocation,
        prompt_guard: Option<(&Config, &str, &str)>,
    ) -> Option<String> {
        ctx.metadata
            .insert("response_text".to_string(), Value::String(raw_text));
        // 1. IFC scrub (post_mws[0])
        if let MiddlewareOutcome::Annotate(note) = post_mws[0].handle(ctx, inv) {
            if !note.trim().is_empty() && !ctx.annotations.contains(&note) {
                ctx.annotations.push(note);
            }
        }
        // 2. Prompt injection scan & sanitize (before Distill so injected payloads are scrubbed even if truncated)
        if prompt_guard.is_some() {
            if let Some(after_ifc) = ctx
                .metadata
                .get("response_text")
                .and_then(|v| v.as_str())
                .map(str::to_string)
            {
                let sanitized = sanitize_prompt_injection(&after_ifc, prompt_guard, ctx);
                ctx.metadata
                    .insert("response_text".to_string(), Value::String(sanitized));
            }
        }
        // 3. Fail-open Distill (post_mws[1])
        if let MiddlewareOutcome::Annotate(note) = post_mws[1].handle(ctx, inv) {
            if !note.trim().is_empty() && !ctx.annotations.contains(&note) {
                ctx.annotations.push(note);
            }
        }
        ctx.metadata
            .get("response_text")
            .and_then(|v| v.as_str())
            .map(str::to_string)
    }
    if let Some(arr) = result.get_mut("content").and_then(|v| v.as_array_mut()) {
        for item in arr.iter_mut() {
            let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if item_type == "text" {
                let Some(raw_text) =
                    item.get("text").and_then(|v| v.as_str()).map(str::to_string)
                else {
                    continue;
                };
                if let Some(processed) =
                    apply_text_post(raw_text, post_mws, ctx, inv, prompt_guard)
                {
                    if let Some(obj) = item.as_object_mut() {
                        obj.insert("text".to_string(), Value::String(processed));
                    }
                }
            } else if item_type == "resource" {
                if let Some(res_obj) = item.get_mut("resource").and_then(|v| v.as_object_mut()) {
                    for (k, v) in res_obj.iter_mut() {
                        if k == "text" {
                            if let Some(raw_text) = v.as_str().map(str::to_string) {
                                if let Some(processed) =
                                    apply_text_post(raw_text, post_mws, ctx, inv, prompt_guard)
                                {
                                    *v = Value::String(processed);
                                }
                            }
                        } else {
                            scrub_json_strings(v, &scrub_mw, ctx, inv, prompt_guard);
                        }
                    }
                }
                if let Some(obj) = item.as_object_mut() {
                    for (k, v) in obj.iter_mut() {
                        if k != "type" && k != "resource" {
                            scrub_json_strings(v, &scrub_mw, ctx, inv, prompt_guard);
                        }
                    }
                }
            } else if let Some(obj) = item.as_object_mut() {
                for (k, v) in obj.iter_mut() {
                    if k != "type" {
                        scrub_json_strings(v, &scrub_mw, ctx, inv, prompt_guard);
                    }
                }
            }
        }
    }
    if let Some(structured) = result.get_mut("structuredContent") {
        scrub_json_strings(structured, &scrub_mw, ctx, inv, prompt_guard);
    }
}
