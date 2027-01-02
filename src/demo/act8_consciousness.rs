//! Demo 第 8 幕：意识觉醒与自动逆熵（RFC 42）
//!
//! 在独立 `:memory:` 沙盒内现场演示：
//! 1. 注入两条相互冲突的记忆与一条高摩擦事实，自由能 `F(t)` 越过点火阈值 `θ`；
//! 2. `morning_epiphany` 模式仅生成 `<= 280 B` 晨间顿悟脉冲，后台 0 LLM 调用；
//! 3. 传出副本（Corollary Discharge）门禁：
//!    - 无实证锚点的空想独白 -> `quarantined_rumination` + 进入 72h 冷却隔离；
//!    - 附真实 `evidence_refs` 且完成冲突收敛的独白 -> `settled_negentropy` 真逆熵结晶。

use std::time::Instant;

use anyhow::Result;
use serde_json::json;

use super::{DemoBlackScreenMirror, DemoExecutionResult, DemoScenarioMeta};
use crate::body::consciousness::{
    consume_morning_epiphany_for_brief, pulse_consciousness, MAX_EPIPHANY_BRIEF_BYTES,
};
use crate::body::consciousness_context::hydrate_somatic_context_cards;
use crate::body::consciousness_hypothesis::build_introspection_thread;
use crate::body::consciousness_verify::{settle_awakening, SettleAwakeningInput};
use crate::config::ConsciousnessConfig;
use crate::memory::MemoryManager;
use crate::storage::Storage;

pub fn scenario_meta() -> DemoScenarioMeta {
    DemoScenarioMeta {
        id: "scene-8".to_string(),
        order: 8,
        title: "意识觉醒 & 自动逆熵".to_string(),
        tagline: "平时 0-Token 潜伏，失调越阈值才点火；没有宿主实证锚点的“喃喃自语”直接隔离".to_string(),
        category: "DMN Consciousness (RFC 42)".to_string(),
        analogy: "高段位工程师从不会每小时发呆刷 10 万 token 写日记；只在架构出现矛盾冲突时灵光一现，早上开会一句点破，且必须拿出日志/指标实证才能合入决策。".to_string(),
        intent_summary: "现场演练第七涌现中枢（DMN 自由能点火）：对比盲目 Cron 空转 vs 自由能阈值点火 + 传出副本反反刍门禁。".to_string(),
        without_body_summary: "用定时任务每小时调大模型“自我反思”，一天白烧数万 Token 却产出大量无实证鸡汤和重复记忆，把向量库污染成垃圾场。".to_string(),
        mcp_tools: vec!["body_ops_state".into()],
        cli_command: "agent-body body awaken pulse --dry-run --json".to_string(),
    }
}

pub fn run_scene_8() -> Result<DemoExecutionResult> {
    let t0 = Instant::now();
    let sandbox = Storage::open_in_memory()?;
    let mm = MemoryManager::new(sandbox.clone());

    // 制造两组真实失调冲突 + 足够张力越过阈值
    let m1_id = mm.add(
        "fact",
        "部署约定：生产服务默认监听端口 8756 并在本机 SQLite WAL 模式运行",
        Some("deploy.port=8756"),
        Some("demo:consciousness"),
        vec!["conflict:deploy.port".to_string()],
    )?;
    let m2_id = mm.add(
        "fact",
        "部署约定：生产服务已临时改到端口 9901（待验证冲突副本）",
        Some("deploy.port=9901"),
        Some("demo:consciousness"),
        vec!["conflict:deploy.port".to_string()],
    )?;
    let m3_id = mm.add(
        "fact",
        "缓存策略：热点配置 TTL 为 60s",
        Some("cache.ttl=60s"),
        Some("demo:consciousness"),
        vec!["conflict:cache.ttl".to_string()],
    )?;
    let m4_id = mm.add(
        "fact",
        "缓存策略：热点配置 TTL 为 300s（旧文档冲突）",
        Some("cache.ttl=300s"),
        Some("demo:consciousness"),
        vec!["conflict:cache.ttl".to_string()],
    )?;
    let m5_id = mm.add(
        "experience",
        "复盘摩擦：连续两次切换分支后配置漂移引发重启失败",
        Some("config drift friction"),
        Some("demo:consciousness"),
        vec!["retro".to_string()],
    )?;
    // 构造一对正交领域决策被词面相似度误标为互相隔离（验证 coexist:<a_id>:<b_id> 无损并存解绑）
    let orth_a_id = mm.add(
        "decision",
        "记忆治理准则：写入边界执行证据分级，置顶真相禁止被未经验证推断覆盖",
        Some("rfc27.revision.guard"),
        Some("demo:consciousness"),
        vec!["rfc27".to_string()],
    )?;
    let orth_b_id = mm.add(
        "decision",
        "意识唤醒准则：三网耦合仅在自由能越过变构阈值时点火，结案必须核验传出副本",
        Some("rfc42.triple.network"),
        Some("demo:consciousness"),
        vec!["rfc42".to_string()],
    )?;
    if let (Ok(Some(mut rec_a)), Ok(Some(mut rec_b))) = (
        sandbox.get_memory_by_id(&orth_a_id),
        sandbox.get_memory_by_id(&orth_b_id),
    ) {
        rec_a.contradiction_refs = vec![orth_b_id.clone()];
        rec_a.trust_level = "low".to_string();
        rec_b.contradiction_refs = vec![orth_a_id.clone()];
        rec_b.trust_level = "low".to_string();
        sandbox.insert_memory(&rec_a)?;
        sandbox.insert_memory(&rec_b)?;
    }

    let cfg = ConsciousnessConfig {
        enabled: true,
        mode: "morning_epiphany".to_string(),
        ignition_threshold: 25.0,
        daily_token_budget: 16_000,
        max_tokens_per_awakening: 4_000,
        rumination_cooldown_hours: 72,
        ..ConsciousnessConfig::default()
    };

    // 1. 触发自由能脉动点火
    let pulse = pulse_consciousness(&sandbox, &cfg, false)?;
    let impulse = pulse
        .impulse
        .clone()
        .ok_or_else(|| anyhow::anyhow!("scene-8 沙盒预期点火生成 impulse，但未触发"))?;
    let epiphany_line = consume_morning_epiphany_for_brief(&sandbox, &cfg).unwrap_or_default();
    let hydrated_cards = hydrate_somatic_context_cards(&sandbox, &impulse.evidence_refs);

    // 2. 反刍空想尝试（伪造锚点）-> 必须被隔离
    let rumination = settle_awakening(
        &sandbox,
        &cfg,
        SettleAwakeningInput {
            impulse_id: impulse.impulse_id.clone(),
            monologue_summary: "我觉得系统似乎有某种深层哲学矛盾，建议大家多反思多沟通。".to_string(),
            evidence_refs: vec!["mem:nonexistent-fake-anchor".to_string()],
            resolved_conflicts: Vec::new(),
            proposed_memory_note: Some("应该多写一些反思日记".to_string()),
            expected_prediction: None,
            tokens_spent: 0,
            driver_id: Some("demo-rumination".to_string()),
            dry_run: false,
        },
    )?;

    // 3. 真逆熵结晶（引用真实水合锚点：归档重复冲突副本 + 无损解绑正交决策并存）
    let crystal = settle_awakening(
        &sandbox,
        &cfg,
        SettleAwakeningInput {
            impulse_id: impulse.impulse_id.clone(),
            monologue_summary: "核验水合证据卡片：归档 deploy.port 与 cache.ttl 临时旧副本，并对 rfc27/rfc42 正交架构决策执行无损解绑并存。".to_string(),
            evidence_refs: vec![
                format!("mem:{m1_id}"),
                format!("mem:{m3_id}"),
                format!("mem:{m5_id}"),
                format!("mem:{orth_a_id}"),
            ],
            resolved_conflicts: vec![
                m2_id,
                m4_id,
                format!("coexist:{orth_a_id}:{orth_b_id}"),
            ],
            proposed_memory_note: Some("现网端口与缓存 TTL 已收敛旧副本，正交架构决策已无损解绑并存".to_string()),
            expected_prediction: Some(format!("memory_pair_unlinked:{orth_a_id}:{orth_b_id}")),
            tokens_spent: 0,
            driver_id: Some("demo-crystal".to_string()),
            dry_run: false,
        },
    )?;
    let post_pulse = pulse_consciousness(&sandbox, &cfg, false)?;
    let thread = build_introspection_thread(&sandbox);

    let elapsed_us = t0.elapsed().as_micros();
    let epiphany_bytes = epiphany_line.len();

    Ok(DemoExecutionResult {
        scenario_id: "scene-8".to_string(),
        title: "意识觉醒 & 自动逆熵".to_string(),
        tagline: "平时 0-Token 潜伏，失调越阈值才点火；没有宿主实证锚点的“喃喃自语”直接隔离".to_string(),
        analogy: "高段位工程师从不会每小时发呆刷 10 万 token 写日记；只在架构出现矛盾冲突时灵光一现，早上开会一句点破，且必须拿出日志/指标实证才能合入决策。".to_string(),
        intent_summary: "现场演练第七涌现中枢（DMN 自由能点火）：对比盲目 Cron 空转 vs 自由能阈值点火 + 传出副本反反刍门禁。".to_string(),
        hero_metrics: vec![
            json!({"label": "后台 Token / 顿悟体积", "value": format!("0 tok · {epiphany_bytes}/{MAX_EPIPHANY_BRIEF_BYTES}B"), "tone": "ok"}),
            json!({"label": "空想反刍拦截", "value": if !rumination.accepted { "已隔离 72h" } else { "未拦截" }, "tone": "warn"}),
            json!({"label": "真逆熵自由能下降", "value": format!("ΔF = {:.1}", crystal.delta_f), "tone": "ok"}),
        ],
        elapsed_us,
        without_body: json!({
            "action": "每小时用 Cron 唤醒大模型执行无约束“自我反思与整理”",
            "failure": "即使系统完全健康也照烧 Token，产出大量无锚点鸡汤，反过来污染长期记忆并制造新的检索噪音",
            "cost": "每天 24 次空转调用 / 数万无效 Token / 记忆熵增恶化",
            "symptom": "AI 像失眠患者一样循环反刍同一个模糊担忧，没有关闭条件，也无法验证是否真的解决了冲突。",
            "risk": "预算耗尽、幻觉自循环、重要置顶事实被低质反思覆盖",
        }),
        with_body: json!({
            "impulse_id": impulse.impulse_id,
            "impulse_fp": impulse.impulse_fp,
            "network_state": pulse.after.network_state,
            "dominant_channel": pulse.after.dominant_channel,
            "free_energy_before": pulse.after.free_energy_score,
            "effective_ignition_threshold": pulse.after.ignition_threshold,
            "context_cards_hydrated": hydrated_cards.len(),
            "hydrated_card_tags": hydrated_cards.iter().map(|c| json!({"ref_id": c.ref_id, "tags": c.tags})).collect::<Vec<_>>(),
            "epiphany_brief_line": epiphany_line,
            "epiphany_bytes": epiphany_bytes,
            "rumination_attempt": {
                "accepted": rumination.accepted,
                "status": rumination.status,
                "reason": rumination.reason,
                "cooldown_until": rumination.cooldown_until,
            },
            "negentropy_crystal": {
                "accepted": crystal.accepted,
                "status": crystal.status,
                "verified_refs": crystal.verified_refs,
                "conflicts_closed": crystal.conflicts_closed,
                "delta_f": crystal.delta_f,
                "crystal_memory_id": crystal.crystal_memory_id,
                "hypothesis_id": crystal.hypothesis_id,
                "hypothesis_predicate": crystal.hypothesis_predicate,
            },
            "forward_verification": {
                "hypotheses_confirmed": post_pulse.hypotheses_confirmed,
                "hypotheses_falsified": post_pulse.hypotheses_falsified,
            },
            "introspection_thread": thread,
        }),
        roi_metrics: json!({
            "background_tokens_spent": 0,
            "epiphany_bytes": epiphany_bytes,
            "epiphany_limit_bytes": MAX_EPIPHANY_BRIEF_BYTES,
            "rumination_blocked": !rumination.accepted,
            "conflicts_closed": crystal.conflicts_closed,
            "delta_f": crystal.delta_f,
        }),
        speaker_notes: "所谓的“脑内喃喃自语”，本质上是自由能预测误差越过阈值时的一次全局工作空间点火。我们把“0-Token 躯体 DMN 潜伏”和“外置可拔插慢思考驱动”彻底拆开：平时一分钱 Token 不花，只在真正出现失调冲突时在下次开工简报里顺路塞进不到 280 字节的晨间顿悟；任何想结案入库的独白，必须先通过传出副本实证核验，编不出真实证据就当反刍隔离冷却 72 小时。".to_string(),
        black_screen_mirror: DemoBlackScreenMirror {
            cli_command: "agent-body body awaken pulse --dry-run --json".to_string(),
            mcp_tool: "body_ops_state".to_string(),
            mcp_arguments: json!({"action": "awaken_pulse", "dry_run": true}),
        },
    })
}
