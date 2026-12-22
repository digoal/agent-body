//! MCP Gateway Post 阶段输出中间件流水线（RFC 24 / v1.4 B2）
//!
//! 职责：对上游与原生 `tools/call` 结果执行 IFC 凭据擦除与 Fail-Open 输出蒸馏，
//! 覆盖 `content[].text`、`content[].resource`、`content[]` 其余字段与 `structuredContent`。

use std::sync::Arc;

use serde_json::Value;

use crate::body::ifc_vault::BoundarySecretVault;
use crate::hooks::bus::{BusContext, BusInvocation, MiddlewareOutcome, ReflexMiddleware};
use crate::hooks::middleware::{DistillPostMiddleware, IfcOutputScrubMiddleware};

pub(crate) fn apply_post_middlewares_to_result(
    vault: &Arc<BoundarySecretVault>,
    distill_max_lines: usize,
    distill_max_bytes: usize,
    result: &mut Value,
    ctx: &mut BusContext,
    inv: &BusInvocation,
    is_err: bool,
) {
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
                if let Some(processed) =
                    ctx.metadata.get("response_text").and_then(|v| v.as_str())
                {
                    *s = processed.to_string();
                }
            }
            Value::Array(arr) => {
                for item in arr.iter_mut() {
                    scrub_json_strings(item, scrub_mw, ctx, inv);
                }
            }
            Value::Object(map) => {
                for (_, v) in map.iter_mut() {
                    scrub_json_strings(v, scrub_mw, ctx, inv);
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
    ) -> Option<String> {
        ctx.metadata
            .insert("response_text".to_string(), Value::String(raw_text));
        for mw in post_mws {
            if let MiddlewareOutcome::Annotate(note) = mw.handle(ctx, inv) {
                if !note.trim().is_empty() && !ctx.annotations.contains(&note) {
                    ctx.annotations.push(note);
                }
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
                if let Some(processed) = apply_text_post(raw_text, post_mws, ctx, inv) {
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
                                    apply_text_post(raw_text, post_mws, ctx, inv)
                                {
                                    *v = Value::String(processed);
                                }
                            }
                        } else {
                            scrub_json_strings(v, &scrub_mw, ctx, inv);
                        }
                    }
                }
                if let Some(obj) = item.as_object_mut() {
                    for (k, v) in obj.iter_mut() {
                        if k != "type" && k != "resource" {
                            scrub_json_strings(v, &scrub_mw, ctx, inv);
                        }
                    }
                }
            } else if let Some(obj) = item.as_object_mut() {
                for (k, v) in obj.iter_mut() {
                    if k != "type" {
                        scrub_json_strings(v, &scrub_mw, ctx, inv);
                    }
                }
            }
        }
    }
    if let Some(structured) = result.get_mut("structuredContent") {
        scrub_json_strings(structured, &scrub_mw, ctx, inv);
    }
}
