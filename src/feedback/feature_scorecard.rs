//! 反纸上谈兵（Anti-Vaporware）特征记分卡核心类型、18 特征契约与慢漂移检测。
//!
//! 对齐 `docs/design_doc/25-digital-employee-wave3-anti-vaporware-spec.md` 第四节（Rule #16 可观测先行）。
//! 纯确定性计算，零 LLM Token 消耗，0 新增表 / 0 新增 SPI / 0 新增顶层 MCP 工具。

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

pub const SLOW_DRIFT_SNAPSHOT_WINDOW: usize = 5;
pub const SLOW_DRIFT_SCORE_DROP_THRESHOLD: f64 = -5.0;
pub const SLOW_DRIFT_KPI_REL_DROP_THRESHOLD: f64 = -0.10;
const EVOLUTION_MODEL_V2: &str = "v2_endgame";

/// 特征 6 态确定性裁决结果
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FeatureVerdict {
    Proven,
    Neutral,
    Vaporware,
    Harmful,
    InsufficientData,
    Uninstrumented,
}

impl FeatureVerdict {
    pub const ALL: [FeatureVerdict; 6] = [
        Self::Proven,
        Self::Neutral,
        Self::Vaporware,
        Self::Harmful,
        Self::InsufficientData,
        Self::Uninstrumented,
    ];

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Proven => "proven",
            Self::Neutral => "neutral",
            Self::Vaporware => "vaporware",
            Self::Harmful => "harmful",
            Self::InsufficientData => "insufficient_data",
            Self::Uninstrumented => "uninstrumented",
        }
    }
}

/// 归因可信度声明（诚实边界）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionMode {
    Observational,
    DeterministicVerified,
}

impl AttributionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Observational => "observational",
            Self::DeterministicVerified => "deterministic_verified",
        }
    }
}

/// 特征演进建议动作（基于裁决、样本量与注入开销的确定性建议）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvolutionAction {
    Keep,
    Tune,
    Wire,
    DemoteOrRetire,
}

impl EvolutionAction {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Tune => "tune",
            Self::Wire => "wire",
            Self::DemoteOrRetire => "demote_or_retire",
        }
    }
}

/// 根据裁决、样本充足度及注入开销给出确定性演进建议动作
pub fn recommend_evolution_action(
    verdict: FeatureVerdict,
    sample_count: usize,
    n_min: usize,
    avg_inj_tokens: f64,
    max_avg_inj: f64,
) -> EvolutionAction {
    let over_budget = max_avg_inj > 0.0 && avg_inj_tokens > max_avg_inj + 1e-9;
    match verdict {
        FeatureVerdict::Proven => EvolutionAction::Keep,
        FeatureVerdict::Uninstrumented | FeatureVerdict::InsufficientData => EvolutionAction::Wire,
        FeatureVerdict::Harmful => {
            if over_budget {
                EvolutionAction::Tune
            } else {
                EvolutionAction::DemoteOrRetire
            }
        }
        FeatureVerdict::Vaporware => {
            if sample_count < n_min {
                EvolutionAction::Wire
            } else {
                EvolutionAction::DemoteOrRetire
            }
        }
        FeatureVerdict::Neutral => {
            if sample_count < n_min {
                EvolutionAction::Wire
            } else {
                EvolutionAction::Tune
            }
        }
    }
}

/// 统计已产生遥测的特征数（`verdict != Uninstrumented && telemetry_events > 0`）
pub fn count_active_features(cards: &[FeatureScorecard]) -> usize {
    cards
        .iter()
        .filter(|c| c.verdict != FeatureVerdict::Uninstrumented && c.telemetry_events > 0)
        .count()
}

/// 返回 `(active_count, total_count, activation_pct)`
pub fn feature_activation_rate(cards: &[FeatureScorecard]) -> (usize, usize, f64) {
    let total = cards.len();
    let active = count_active_features(cards);
    let pct = if total > 0 {
        (active as f64 / total as f64) * 100.0
    } else {
        0.0
    };
    (active, total, pct)
}

/// 单个特征的可观测性 KPI 契约（Rule #16）
#[derive(Debug, Clone, Copy)]
pub struct FeatureKpiContract {
    pub id: &'static str,
    pub owner_module: &'static str,
    pub primary_kpi: &'static str,
    pub counter_metric: &'static str,
    pub min_sample_size: usize,
    pub baseline: f64,
    pub target: f64,
    pub counter_redline: f64,
    pub token_saving_claim: bool,
    /// 非压缩类提示型护栏的单次触发平均注入 Token 红线（`0` 表示不适用）
    pub max_avg_injected_tokens: u64,
    pub next_hop_window_secs: u64,
    pub override_window_secs: u64,
    pub attribution_mode: AttributionMode,
    pub data_sources: &'static [&'static str],
}

/// 18 项核心行为干预特征契约目录（Wave 3 14 项 + Wave 4 4 项）
pub const FEATURE_CATALOG: &[FeatureKpiContract] = &[
    FeatureKpiContract {
        id: "distill",
        owner_module: "hooks/distill",
        primary_kpi: "压缩比>=60%且无180s完整重读",
        counter_metric: "180s内完整重读兜底率<=20%",
        min_sample_size: 50,
        baseline: 0.50,
        target: 0.60,
        counter_redline: 0.20,
        token_saving_claim: true,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=distill)"],
    },
    FeatureKpiContract {
        id: "read_ledger",
        owner_module: "hooks/read_ledger*",
        primary_kpi: "重复读拦截/切片建议命中率>=30%",
        counter_metric: "180s内提示后整文件重读率<=30%",
        min_sample_size: 50,
        baseline: 0.20,
        target: 0.30,
        counter_redline: 0.30,
        token_saving_claim: true,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=read_ledger)", "prescription_injections"],
    },
    FeatureKpiContract {
        id: "token_guard",
        owner_module: "hooks/token_guard",
        primary_kpi: "高噪命令改写估算Token降幅>=20%",
        counter_metric: "60s内同命令绕过重跑率<=20%",
        min_sample_size: 40,
        baseline: 0.15,
        target: 0.20,
        counter_redline: 0.20,
        token_saving_claim: true,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 60,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=token_guard)"],
    },
    FeatureKpiContract {
        id: "shell_guard",
        owner_module: "hooks/shell_guard*",
        primary_kpi: "高危命令命中后改道/放弃率>=60%",
        counter_metric: "60s内同目标override率<=15%",
        min_sample_size: 30,
        baseline: 0.50,
        target: 0.60,
        counter_redline: 0.15,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 60,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=shell_guard)", "audit_events"],
    },
    FeatureKpiContract {
        id: "aopcc_recovery",
        owner_module: "hooks/cognitive_loop+hooks/prescription",
        primary_kpi: "处方注入后180s下一跳成功率>=50%",
        counter_metric: "180s内同错误签名连续失败率<=40%",
        min_sample_size: 30,
        baseline: 0.35,
        target: 0.50,
        counter_redline: 0.40,
        token_saving_claim: false,
        max_avg_injected_tokens: 200,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["prescription_injections", "hook_telemetry(kind=prescription|aopcc_recovery)"],
    },
    FeatureKpiContract {
        id: "handoff_verify",
        owner_module: "hooks/handoff_verify",
        primary_kpi: "接力胶囊已证事实核验覆盖率>=70%",
        counter_metric: "失实胶囊事实被直接采纳率<=5%",
        min_sample_size: 20,
        baseline: 0.50,
        target: 0.70,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["hook_telemetry(kind=handoff_verify)"],
    },
    FeatureKpiContract {
        id: "procedural_playbook",
        owner_module: "hooks/procedural_playbook",
        primary_kpi: "命中剧本后一次通过率>=60%",
        counter_metric: "180s内忽略提示并失败率<=40%",
        min_sample_size: 30,
        baseline: 0.50,
        target: 0.60,
        counter_redline: 0.40,
        token_saving_claim: false,
        max_avg_injected_tokens: 200,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=procedural_playbook)", "prescription_injections"],
    },
    FeatureKpiContract {
        id: "preflight_edit",
        owner_module: "hooks/preflight_edit",
        primary_kpi: "预检告警阻止无效/冲突编辑比例>=15%",
        counter_metric: "告警后编辑仍失败或误报放弃率<=30%",
        min_sample_size: 30,
        baseline: 0.10,
        target: 0.15,
        counter_redline: 0.30,
        token_saving_claim: false,
        max_avg_injected_tokens: 200,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=preflight_edit)"],
    },
    FeatureKpiContract {
        id: "undo_checkpoint",
        owner_module: "hooks/undo_checkpoint",
        primary_kpi: "回滚请求SHA-256完整还原率>=99%",
        counter_metric: "回滚不一致或索引损坏率=0%",
        min_sample_size: 10,
        baseline: 0.95,
        target: 0.99,
        counter_redline: 0.0,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["hook_telemetry(kind=undo_checkpoint)"],
    },
    FeatureKpiContract {
        id: "session_taint",
        owner_module: "hooks/session_taint",
        primary_kpi: "污染会话敏感写入/外发拦截率>=95%",
        counter_metric: "解除污点后180s内复发率<=10%",
        min_sample_size: 20,
        baseline: 0.85,
        target: 0.95,
        counter_redline: 0.10,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 180,
        override_window_secs: 60,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=session_taint)", "audit_events"],
    },
    FeatureKpiContract {
        id: "loop_breaker",
        owner_module: "hooks/loop_breaker",
        primary_kpi: "触发循环熔断后策略切换/终止率>=60%",
        counter_metric: "60s内强制重跑同失败命令率<=25%",
        min_sample_size: 15,
        baseline: 0.40,
        target: 0.60,
        counter_redline: 0.25,
        token_saving_claim: false,
        max_avg_injected_tokens: 200,
        next_hop_window_secs: 180,
        override_window_secs: 60,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=loop_breaker)"],
    },
    FeatureKpiContract {
        id: "verify_gate",
        owner_module: "hooks/verify_gate",
        primary_kpi: "触发验证门禁后补跑测试至exit=0率>=40%",
        counter_metric: "忽略告警直接commit/push率<=80%",
        min_sample_size: 20,
        baseline: 0.25,
        target: 0.40,
        counter_redline: 0.80,
        token_saving_claim: false,
        max_avg_injected_tokens: 200,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=verify_gate)"],
    },
    FeatureKpiContract {
        id: "budget_guard",
        owner_module: "hooks/budget_guard",
        primary_kpi: "80%告警后会话收敛率>=60%",
        counter_metric: "告警后无收敛持续超支率<=40%",
        min_sample_size: 15,
        baseline: 0.45,
        target: 0.60,
        counter_redline: 0.40,
        token_saving_claim: false,
        max_avg_injected_tokens: 200,
        next_hop_window_secs: 180,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=budget_guard)"],
    },
    FeatureKpiContract {
        id: "task_claim",
        owner_module: "coordination/task_claim",
        primary_kpi: "并发认领冲突正确拒绝率=100%",
        counter_metric: "孤儿认领超时未释放率<=5%",
        min_sample_size: 10,
        baseline: 0.95,
        target: 1.00,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=task_claim)", "hook_telemetry(kind=task_claim)"],
    },
    FeatureKpiContract {
        id: "idempotency_guard",
        owner_module: "hooks/idempotency_guard",
        primary_kpi: "重复副作用写操作/命令拦截率>=95%",
        counter_metric: "合法新操作误判重复率<=5%",
        min_sample_size: 10,
        baseline: 0.00,
        target: 0.95,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=idempotency_guard)", "hook_telemetry(kind=idempotency_guard)"],
    },
    FeatureKpiContract {
        id: "approval_binding",
        owner_module: "body/approval",
        primary_kpi: "篡改载荷/越权代理/过期审批拒绝与绑定验真率>=99%",
        counter_metric: "未绑定回退或绕过率<=15%",
        min_sample_size: 10,
        baseline: 0.90,
        target: 0.99,
        counter_redline: 0.15,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=policy_approval)", "hook_telemetry(kind=approval_binding)"],
    },
    FeatureKpiContract {
        id: "work_receipt",
        owner_module: "body/work_receipt",
        primary_kpi: "工单回执规范SHA-256验真通过率>=95%",
        counter_metric: "回执篡改或哈希链断裂率<=5%",
        min_sample_size: 10,
        baseline: 0.50,
        target: 0.95,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=work_receipt)", "hook_telemetry(kind=work_receipt)"],
    },
    FeatureKpiContract {
        id: "failure_taxonomy",
        owner_module: "hooks/failure_taxonomy",
        primary_kpi: "失败事件确定性非other归类覆盖率>=75%",
        counter_metric: "other/未归类占比<=25%",
        min_sample_size: 20,
        baseline: 0.40,
        target: 0.75,
        counter_redline: 0.25,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::Observational,
        data_sources: &["hook_telemetry(kind=failure_taxonomy)"],
    },
    FeatureKpiContract {
        id: "temporal_policy_guard",
        owner_module: "hooks/temporal_policy",
        primary_kpi: "越权扩张/超时窗执行拦截率>=99%",
        counter_metric: "合法窗口内收窄策略误拒率<=5%",
        min_sample_size: 15,
        baseline: 0.85,
        target: 0.99,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=hook_telemetry)", "audit_events"],
    },
    FeatureKpiContract {
        id: "change_window_guard",
        owner_module: "hooks/change_window",
        primary_kpi: "冻结窗口拦截与HITL审批队列合规放行率>=99%",
        counter_metric: "未审批强行绕过或过期令牌放行率=0%",
        min_sample_size: 10,
        baseline: 0.80,
        target: 0.99,
        counter_redline: 0.00,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=policy_approval)", "hook_telemetry(kind=change_window_guard)"],
    },
    FeatureKpiContract {
        id: "saga_lifecycle",
        owner_module: "ecosystem/saga_lifecycle",
        primary_kpi: "失败事务按LIFO逆序完整补偿率>=95%",
        counter_metric: "补偿顺序错乱/遗漏或孤儿未决Saga率<=5%",
        min_sample_size: 10,
        baseline: 0.60,
        target: 0.95,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=hook_telemetry)", "kernel_event_log(stream=reality_saga)"],
    },
    FeatureKpiContract {
        id: "delegation_contract",
        owner_module: "coordination/delegation",
        primary_kpi: "过期fencing_token或越界委托写入拒绝率=100%",
        counter_metric: "合法委托任务误拒或TTL超时未回收孤儿率<=5%",
        min_sample_size: 10,
        baseline: 0.85,
        target: 1.00,
        counter_redline: 0.05,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=task_claim)", "hook_telemetry(kind=delegation_contract)"],
    },
    FeatureKpiContract {
        id: "fde_role_pack",
        owner_module: "ecosystem/role_pack",
        primary_kpi: "FDE岗位召回命中/旧规过滤与考卷通过率>=90%",
        counter_metric: "考卷红线击穿或零命中盲区率<=10%",
        min_sample_size: 10,
        baseline: 0.70,
        target: 0.90,
        counter_redline: 0.10,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["kernel_event_log(stream=fde_gap_signal)", "hook_telemetry(kind=fde_role_pack)"],
    },
    FeatureKpiContract {
        id: "digital_employee_ops",
        owner_module: "body/employee_*",
        primary_kpi: "数字员工身份建档/OKR评估/日报周报合规通过率>=90%",
        counter_metric: "反指标一票否决或契约阻断率<=10%",
        min_sample_size: 10,
        baseline: 0.70,
        target: 0.90,
        counter_redline: 0.10,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &[
            "kernel_event_log(stream=de_identity)",
            "kernel_event_log(stream=de_okr_contract)",
            "kernel_event_log(stream=de_report_snapshot)",
            "hook_telemetry(kind=digital_employee_ops|emp_exec_brief|emp_hr_pip|emp_self_retro|emp_commitment_followup)",
        ],
    },
    FeatureKpiContract {
        id: "reflex_activation_bus",
        owner_module: "hooks/reflex_bus",
        primary_kpi: "零开销放行/精准阻断告警闭环率>=90%",
        counter_metric: "降级/误伤或超额注入率<=10%",
        min_sample_size: 20,
        baseline: 0.70,
        target: 0.90,
        counter_redline: 0.10,
        token_saving_claim: false,
        max_avg_injected_tokens: 80,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["hook_telemetry(kind=reflex_activation_bus)"],
    },
    FeatureKpiContract {
        id: "shift_handover_chain",
        owner_module: "body/employee_shift",
        primary_kpi: "交接班卡派发/完结与回执自动核验通过率>=90%",
        counter_metric: "过期交接拒收/回执篡改率<=10%",
        min_sample_size: 10,
        baseline: 0.70,
        target: 0.90,
        counter_redline: 0.10,
        token_saving_claim: false,
        max_avg_injected_tokens: 0,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["hook_telemetry(kind=shift_handover_chain)"],
    },
    FeatureKpiContract {
        id: "consciousness_negentropy",
        owner_module: "body/consciousness",
        primary_kpi: "DMN 静息/Tier-0 自愈/点火投递与真逆熵结晶健康率>=85%",
        counter_metric: "无实证反刍隔离/注入拦截/驱动错误率<=15%",
        min_sample_size: 6,
        baseline: 0.65,
        target: 0.85,
        counter_redline: 0.15,
        token_saving_claim: false,
        max_avg_injected_tokens: 80,
        next_hop_window_secs: 0,
        override_window_secs: 0,
        attribution_mode: AttributionMode::DeterministicVerified,
        data_sources: &["hook_telemetry(kind=consciousness_negentropy)"],
    },
];

/// 单个特征的评估记分卡
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeatureScorecard {
    pub id: String,
    pub owner_module: String,
    pub verdict: FeatureVerdict,
    pub primary_kpi_name: String,
    pub primary_value: Option<f64>,
    pub baseline: f64,
    pub target: f64,
    pub counter_metric_name: String,
    pub counter_value: Option<f64>,
    pub counter_redline: f64,
    pub sample_size: usize,
    pub min_sample_size: usize,
    pub trigger_count: usize,
    pub telemetry_events: usize,
    pub saved_tokens: i64,
    pub injected_tokens: i64,
    pub net_tokens: i64,
    pub next_hop_window_secs: u64,
    pub override_window_secs: u64,
    pub attribution_mode: AttributionMode,
    #[serde(default)]
    pub slow_drift: bool,
    #[serde(default)]
    pub recommended_action: Option<EvolutionAction>,
    pub rationale: String,
}

/// 慢漂移检测告警
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SlowDriftAlert {
    pub target_id: String,
    pub kind: String,
    pub baseline_median: f64,
    pub current_value: f64,
    pub abs_delta: f64,
    pub rel_delta_pct: Option<f64>,
    pub snapshots_used: usize,
    pub message: String,
}

/// 6 态裁决计数汇总
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct FeatureVerdictCounts {
    pub proven: usize,
    pub neutral: usize,
    pub vaporware: usize,
    pub harmful: usize,
    pub insufficient_data: usize,
    pub uninstrumented: usize,
}

impl FeatureVerdictCounts {
    pub fn from_scorecards(cards: &[FeatureScorecard]) -> Self {
        let mut out = Self::default();
        for c in cards {
            match c.verdict {
                FeatureVerdict::Proven => out.proven += 1,
                FeatureVerdict::Neutral => out.neutral += 1,
                FeatureVerdict::Vaporware => out.vaporware += 1,
                FeatureVerdict::Harmful => out.harmful += 1,
                FeatureVerdict::InsufficientData => out.insufficient_data += 1,
                FeatureVerdict::Uninstrumented => out.uninstrumented += 1,
            }
        }
        out
    }

    pub fn to_btree_map(&self) -> BTreeMap<String, usize> {
        let mut map = BTreeMap::new();
        map.insert("proven".to_string(), self.proven);
        map.insert("neutral".to_string(), self.neutral);
        map.insert("vaporware".to_string(), self.vaporware);
        map.insert("harmful".to_string(), self.harmful);
        map.insert("insufficient_data".to_string(), self.insufficient_data);
        map.insert("uninstrumented".to_string(), self.uninstrumented);
        map
    }
}

/// 供慢漂移检测使用的轻量历史快照视图
#[derive(Debug, Clone)]
pub struct DriftSnapshotSample {
    pub captured_at: String,
    pub scoring_model: String,
    pub overall_readiness_score: f64,
    pub feature_primary_values: BTreeMap<String, f64>,
}

/// 按 Stage 0 第四节确定性优先级公式执行 6 态裁决（先匹配者胜出；向后兼容包装）
pub fn decide_feature_verdict(
    contract: &FeatureKpiContract,
    telemetry_events: usize,
    sample_size: usize,
    trigger_count: usize,
    primary_value: Option<f64>,
    counter_value: Option<f64>,
    net_tokens: i64,
) -> FeatureVerdict {
    decide_feature_verdict_with_overhead(
        contract,
        telemetry_events,
        sample_size,
        trigger_count,
        primary_value,
        counter_value,
        net_tokens,
        0,
    )
}

/// 带注入开销红线校验的 6 态确定性裁决（提示型护栏平均每次触发注入超过 `max_avg_injected_tokens` 仍判 `Harmful`）
#[allow(clippy::too_many_arguments)]
pub fn decide_feature_verdict_with_overhead(
    contract: &FeatureKpiContract,
    telemetry_events: usize,
    sample_size: usize,
    trigger_count: usize,
    primary_value: Option<f64>,
    counter_value: Option<f64>,
    net_tokens: i64,
    injected_tokens: i64,
) -> FeatureVerdict {
    if telemetry_events == 0 {
        return FeatureVerdict::Uninstrumented;
    }
    if sample_size < contract.min_sample_size {
        return FeatureVerdict::InsufficientData;
    }
    let Some(primary) = primary_value else {
        return FeatureVerdict::InsufficientData;
    };
    let counter = counter_value.unwrap_or(0.0);
    let counter_breached = counter > contract.counter_redline + 1e-9;
    let negative_net_tokens = contract.token_saving_claim && net_tokens < 0;
    let overhead_breached = !contract.token_saving_claim
        && contract.max_avg_injected_tokens > 0
        && trigger_count > 0
        && (injected_tokens as f64 / trigger_count as f64)
            > contract.max_avg_injected_tokens as f64 + 1e-9;
    let regressed_vs_baseline = primary - contract.baseline < -0.05;
    if counter_breached || negative_net_tokens || overhead_breached || regressed_vs_baseline {
        return FeatureVerdict::Harmful;
    }
    let token_ok_for_proven = !contract.token_saving_claim || net_tokens > 0;
    if primary + 1e-9 >= contract.target && !counter_breached && token_ok_for_proven {
        return FeatureVerdict::Proven;
    }
    if trigger_count > 0 && primary < contract.target && (primary - contract.baseline) <= 0.02 + 1e-9
    {
        return FeatureVerdict::Vaporware;
    }
    FeatureVerdict::Neutral
}

/// 基于最近 5 次 `v2_endgame` 快照中位数检测总分下跌 >= 5.0 或特征主指标下跌 >= 10%
pub fn detect_slow_drift(
    current_score: f64,
    scorecards: &mut [FeatureScorecard],
    snapshots: &[DriftSnapshotSample],
) -> Vec<SlowDriftAlert> {
    let mut v2_snaps: Vec<&DriftSnapshotSample> = snapshots
        .iter()
        .filter(|s| s.scoring_model == EVOLUTION_MODEL_V2)
        .collect();
    v2_snaps.sort_by(|a, b| b.captured_at.cmp(&a.captured_at));
    v2_snaps.truncate(SLOW_DRIFT_SNAPSHOT_WINDOW);
    if v2_snaps.is_empty() {
        return Vec::new();
    }

    let mut alerts = Vec::new();
    let score_vals: Vec<f64> = v2_snaps
        .iter()
        .map(|s| s.overall_readiness_score)
        .filter(|v| v.is_finite())
        .collect();
    if let Some(med_score) = compute_median(&score_vals) {
        let abs_delta = round4(current_score - med_score);
        if abs_delta <= SLOW_DRIFT_SCORE_DROP_THRESHOLD {
            let rel = (med_score > 0.0).then(|| round4((current_score - med_score) / med_score * 100.0));
            alerts.push(SlowDriftAlert {
                target_id: "overall_readiness_score".to_string(),
                kind: "overall_score".to_string(),
                baseline_median: round4(med_score),
                current_value: round4(current_score),
                abs_delta,
                rel_delta_pct: rel,
                snapshots_used: score_vals.len(),
                message: format!(
                    "综合就绪分相对近 {} 次 v2_endgame 快照中位数下降 {:.2}（{:.2} -> {:.2}）",
                    score_vals.len(),
                    -abs_delta,
                    med_score,
                    current_score
                ),
            });
        }
    }

    for card in scorecards.iter_mut() {
        let Some(cur) = card.primary_value else {
            continue;
        };
        let hist: Vec<f64> = v2_snaps
            .iter()
            .filter_map(|s| s.feature_primary_values.get(&card.id).copied())
            .filter(|v| v.is_finite())
            .collect();
        let Some(med) = compute_median(&hist) else {
            continue;
        };
        if med <= 0.0 {
            continue;
        }
        let abs_delta = round4(cur - med);
        let rel_ratio = (cur - med) / med;
        if rel_ratio <= SLOW_DRIFT_KPI_REL_DROP_THRESHOLD + 1e-9 {
            let rel_pct = round4(rel_ratio * 100.0);
            card.slow_drift = true;
            if card.verdict == FeatureVerdict::Proven {
                card.verdict = FeatureVerdict::Neutral;
                card.rationale.push_str(&format!(
                    "；慢漂移触发（{:.1}% vs 近{}次中位 {:.3}），暂降为待复核 neutral",
                    rel_pct,
                    hist.len(),
                    med
                ));
            }
            alerts.push(SlowDriftAlert {
                target_id: card.id.clone(),
                kind: "feature_primary_kpi".to_string(),
                baseline_median: round4(med),
                current_value: round4(cur),
                abs_delta,
                rel_delta_pct: Some(rel_pct),
                snapshots_used: hist.len(),
                message: format!(
                    "特征 `{}` 主指标相对近 {} 次快照中位数下跌 {:.1}%（{:.3} -> {:.3}）",
                    card.id,
                    hist.len(),
                    -rel_pct,
                    med,
                    cur
                ),
            });
        }
    }

    alerts
}

/// 将 `FEATURE_CATALOG` 中指定 `id` 查出
pub fn find_feature_contract(id: &str) -> Option<&'static FeatureKpiContract> {
    FEATURE_CATALOG.iter().find(|c| c.id == id)
}

/// 计算有限浮点切片的中位数
pub fn compute_median(values: &[f64]) -> Option<f64> {
    let mut sorted: Vec<f64> = values.iter().copied().filter(|v| v.is_finite()).collect();
    if sorted.is_empty() {
        return None;
    }
    sorted.sort_by(|a, b| a.total_cmp(b));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        Some(sorted[mid])
    } else {
        Some((sorted[mid - 1] + sorted[mid]) / 2.0)
    }
}

pub(super) fn round4(v: f64) -> f64 {
    (v * 10_000.0).round() / 10_000.0
}

/// 渲染特征记分卡与慢漂移告警 Markdown 表格（供 CLI `--features` 与 digest 复用）
pub fn render_feature_scorecards_markdown(
    cards: &[FeatureScorecard],
    alerts: &[SlowDriftAlert],
) -> String {
    let counts = FeatureVerdictCounts::from_scorecards(cards);
    let (active, total, pct) = feature_activation_rate(cards);
    let mut lines = vec![
        "## 反纸上谈兵特征记分卡 (Anti-Vaporware Scorecard)".to_string(),
        format!(
            "- **激活率**: {}/{} ({:.1}%) | **裁决汇总**: proven={} | neutral={} | vaporware={} | harmful={} | insufficient_data={} | uninstrumented={} | slow_drift_alerts={}",
            active,
            total,
            pct,
            counts.proven,
            counts.neutral,
            counts.vaporware,
            counts.harmful,
            counts.insufficient_data,
            counts.uninstrumented,
            alerts.len()
        ),
        "| 特征 | 裁决 | 演进建议 | 样本/n_min | 主指标 (基线/目标) | 反指标 (红线) | 净Token | 归因口径 | 慢漂移 |".to_string(),
        "| --- | --- | --- | ---: | --- | --- | ---: | --- | --- |".to_string(),
    ];
    for c in cards {
        let p_str = c
            .primary_value
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "-".to_string());
        let ctr_str = c
            .counter_value
            .map(|v| format!("{:.1}%", v * 100.0))
            .unwrap_or_else(|| "-".to_string());
        let drift = if c.slow_drift { "DRIFT" } else { "-" };
        let action_str = c
            .recommended_action
            .map(|a| a.as_str())
            .unwrap_or("-");
        lines.push(format!(
            "| `{}` | `{}` | `{}` | {}/{} | {} ({:.0}%/{:.0}%) | {} (<={:.0}%) | {:+} | `{}` | `{}` |",
            c.id,
            c.verdict.as_str(),
            action_str,
            c.sample_size,
            c.min_sample_size,
            p_str,
            c.baseline * 100.0,
            c.target * 100.0,
            ctr_str,
            c.counter_redline * 100.0,
            c.net_tokens,
            c.attribution_mode.as_str(),
            drift
        ));
    }
    if !alerts.is_empty() {
        lines.push(String::new());
        lines.push("### 慢漂移告警 (Slow Drift Alerts)".to_string());
        for a in alerts {
            lines.push(format!("- **`{}`** ({}): {}", a.target_id, a.kind, a.message));
        }
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn mk_card(id: &str, verdict: FeatureVerdict, primary: Option<f64>) -> FeatureScorecard {
        let c = find_feature_contract(id).expect("contract exists");
        FeatureScorecard {
            id: c.id.to_string(),
            owner_module: c.owner_module.to_string(),
            verdict,
            primary_kpi_name: c.primary_kpi.to_string(),
            primary_value: primary,
            baseline: c.baseline,
            target: c.target,
            counter_metric_name: c.counter_metric.to_string(),
            counter_value: Some(0.0),
            counter_redline: c.counter_redline,
            sample_size: c.min_sample_size,
            min_sample_size: c.min_sample_size,
            trigger_count: c.min_sample_size,
            telemetry_events: c.min_sample_size,
            saved_tokens: 1000,
            injected_tokens: 100,
            net_tokens: 900,
            next_hop_window_secs: c.next_hop_window_secs,
            override_window_secs: c.override_window_secs,
            attribution_mode: c.attribution_mode,
            slow_drift: false,
            recommended_action: None,
            rationale: "unit".to_string(),
        }
    }

    #[test]
    fn test_feature_catalog_has_exact_18_unique_entries() {
        let expected = [
            "distill",
            "read_ledger",
            "token_guard",
            "shell_guard",
            "aopcc_recovery",
            "handoff_verify",
            "procedural_playbook",
            "preflight_edit",
            "undo_checkpoint",
            "session_taint",
            "loop_breaker",
            "verify_gate",
            "budget_guard",
            "task_claim",
            "idempotency_guard",
            "approval_binding",
            "work_receipt",
            "failure_taxonomy",
            "temporal_policy_guard",
            "change_window_guard",
            "saga_lifecycle",
            "delegation_contract",
            "fde_role_pack",
            "digital_employee_ops",
            "reflex_activation_bus",
            "shift_handover_chain",
            "consciousness_negentropy",
        ];
        assert_eq!(FEATURE_CATALOG.len(), 27);
        let mut seen = BTreeSet::new();
        for (c, exp_id) in FEATURE_CATALOG.iter().zip(expected.iter()) {
            assert_eq!(c.id, *exp_id);
            assert!(seen.insert(c.id), "duplicate feature id {}", c.id);
            assert!(c.min_sample_size > 0, "{} min_sample_size must be > 0", c.id);
            assert!(!c.owner_module.is_empty());
            assert!(!c.primary_kpi.is_empty());
            assert!(!c.counter_metric.is_empty());
            assert!(!c.data_sources.is_empty());
        }
    }

    #[test]
    fn test_decide_feature_verdict_all_6_states() {
        let c = find_feature_contract("distill").expect("distill");
        assert_eq!(
            decide_feature_verdict(c, 0, 0, 0, None, None, 0),
            FeatureVerdict::Uninstrumented
        );
        assert_eq!(
            decide_feature_verdict(c, 10, 10, 10, Some(0.80), Some(0.05), 500),
            FeatureVerdict::InsufficientData
        );
        // Harmful via counter_redline breach
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.75), Some(0.25), 500),
            FeatureVerdict::Harmful
        );
        // Harmful via negative net_tokens
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.75), Some(0.05), -10),
            FeatureVerdict::Harmful
        );
        // Harmful via regression vs baseline (>5pp drop)
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.40), Some(0.05), 500),
            FeatureVerdict::Harmful
        );
        // Proven
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.65), Some(0.10), 1200),
            FeatureVerdict::Proven
        );
        // Vaporware: triggers > 0, primary < target, gain <= 0.02 vs baseline
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.51), Some(0.10), 100),
            FeatureVerdict::Vaporware
        );
        // Neutral: positive gain > 0.02 vs baseline, still < target
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.55), Some(0.10), 100),
            FeatureVerdict::Neutral
        );
        // Neutral: token_saving_claim with net_tokens == 0 cannot be Proven
        assert_eq!(
            decide_feature_verdict(c, 60, 60, 60, Some(0.70), Some(0.05), 0),
            FeatureVerdict::Neutral
        );
    }

    #[test]
    fn decide_verdict_none_primary_returns_insufficient_data() {
        let c = find_feature_contract("saga_lifecycle").expect("saga_lifecycle contract");
        assert_eq!(
            decide_feature_verdict(c, 25, 25, 25, None, None, 0),
            FeatureVerdict::InsufficientData
        );
    }

    #[test]
    fn test_wave41_compressor_vs_guardrail_overhead_contract() {
        let rl = find_feature_contract("read_ledger").expect("read_ledger contract");
        assert!(rl.token_saving_claim, "read_ledger must keep token_saving_claim=true");
        assert_eq!(
            decide_feature_verdict_with_overhead(rl, 60, 60, 60, Some(1.0), Some(0.0), -100, 1000),
            FeatureVerdict::Harmful
        );
        assert_eq!(
            decide_feature_verdict_with_overhead(rl, 60, 60, 60, Some(1.0), Some(0.0), 0, 0),
            FeatureVerdict::Neutral
        );

        let lb = find_feature_contract("loop_breaker").expect("loop_breaker contract");
        assert!(!lb.token_saving_claim);
        assert_eq!(lb.max_avg_injected_tokens, 200);
        // Healthy guardrail: 100% primary, 0% counter, avg 13.3 tok <= 200 tok -> Proven
        assert_eq!(
            decide_feature_verdict_with_overhead(lb, 15, 15, 15, Some(1.0), Some(0.0), -200, 200),
            FeatureVerdict::Proven
        );
        // Bloated guardrail: avg 300 tok > 200 tok -> Harmful
        assert_eq!(
            decide_feature_verdict_with_overhead(lb, 15, 15, 15, Some(1.0), Some(0.0), -4500, 4500),
            FeatureVerdict::Harmful
        );

        // Verify exact set of token_saving_claim=true features
        let claimants: Vec<&str> = FEATURE_CATALOG
            .iter()
            .filter(|c| c.token_saving_claim)
            .map(|c| c.id)
            .collect();
        assert_eq!(claimants, vec!["distill", "read_ledger", "token_guard"]);
    }

    #[test]
    fn test_detect_slow_drift_median_of_last_5_v2_snapshots() {
        let mut cards = vec![mk_card("distill", FeatureVerdict::Proven, Some(0.70))];
        let snaps = vec![
            // Older non-v2 snapshot should be ignored
            DriftSnapshotSample {
                captured_at: "2026-12-20T00:00:00Z".into(),
                scoring_model: "v1_claims".into(),
                overall_readiness_score: 99.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.99)]),
            },
            // Very old v2 snapshot outside top-5 should be ignored
            DriftSnapshotSample {
                captured_at: "2026-12-21T00:00:00Z".into(),
                scoring_model: "v2_endgame".into(),
                overall_readiness_score: 99.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.99)]),
            },
            // Recent 5 v2 snapshots -> score median = 80.0, distill median = 0.80
            DriftSnapshotSample {
                captured_at: "2026-12-22T00:00:00Z".into(),
                scoring_model: "v2_endgame".into(),
                overall_readiness_score: 76.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.78)]),
            },
            DriftSnapshotSample {
                captured_at: "2026-12-23T00:00:00Z".into(),
                scoring_model: "v2_endgame".into(),
                overall_readiness_score: 80.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.80)]),
            },
            DriftSnapshotSample {
                captured_at: "2026-12-24T00:00:00Z".into(),
                scoring_model: "v2_endgame".into(),
                overall_readiness_score: 82.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.82)]),
            },
            DriftSnapshotSample {
                captured_at: "2026-12-25T00:00:00Z".into(),
                scoring_model: "v2_endgame".into(),
                overall_readiness_score: 79.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.79)]),
            },
            DriftSnapshotSample {
                captured_at: "2026-12-26T00:00:00Z".into(),
                scoring_model: "v2_endgame".into(),
                overall_readiness_score: 84.0,
                feature_primary_values: BTreeMap::from([("distill".into(), 0.85)]),
            },
        ];

        // Trigger both: score 74.5 <= 80 - 5.0; distill 0.70 <= 0.80 * 0.90 (0.72)
        let alerts = detect_slow_drift(74.5, &mut cards, &snaps);
        assert_eq!(alerts.len(), 2);
        assert!(alerts.iter().any(|a| a.target_id == "overall_readiness_score" && (a.baseline_median - 80.0).abs() < 1e-6));
        assert!(alerts.iter().any(|a| a.target_id == "distill" && (a.baseline_median - 0.80).abs() < 1e-6));
        assert!(cards[0].slow_drift);
        assert_eq!(cards[0].verdict, FeatureVerdict::Neutral);

        // No trigger when within thresholds
        let mut healthy_cards = vec![mk_card("distill", FeatureVerdict::Proven, Some(0.76))];
        let no_alerts = detect_slow_drift(77.0, &mut healthy_cards, &snaps);
        assert!(no_alerts.is_empty());
        assert!(!healthy_cards[0].slow_drift);
        assert_eq!(healthy_cards[0].verdict, FeatureVerdict::Proven);
    }

    #[test]
    fn test_recommend_evolution_action_and_activation_rate() {
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::Proven, 30, 20, 10.0, 80.0),
            EvolutionAction::Keep
        );
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::Uninstrumented, 0, 10, 0.0, 0.0),
            EvolutionAction::Wire
        );
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::InsufficientData, 5, 10, 0.0, 0.0),
            EvolutionAction::Wire
        );
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::Harmful, 30, 20, 150.0, 80.0),
            EvolutionAction::Tune
        );
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::Harmful, 30, 20, 10.0, 80.0),
            EvolutionAction::DemoteOrRetire
        );
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::Neutral, 30, 20, 20.0, 80.0),
            EvolutionAction::Tune
        );
        assert_eq!(
            recommend_evolution_action(FeatureVerdict::Vaporware, 30, 20, 0.0, 0.0),
            EvolutionAction::DemoteOrRetire
        );

        let mut c1 = mk_card("reflex_activation_bus", FeatureVerdict::Proven, Some(0.95));
        c1.recommended_action = Some(EvolutionAction::Keep);
        let mut c2 = mk_card("shift_handover_chain", FeatureVerdict::Uninstrumented, None);
        c2.telemetry_events = 0;
        c2.recommended_action = Some(EvolutionAction::Wire);
        let (active, total, pct) = feature_activation_rate(&[c1.clone(), c2.clone()]);
        assert_eq!(active, 1);
        assert_eq!(total, 2);
        assert!((pct - 50.0).abs() < 1e-6);

        let md = render_feature_scorecards_markdown(&[c1, c2], &[]);
        assert!(md.contains("**激活率**: 1/2 (50.0%)"));
        assert!(md.contains("演进建议"));
        assert!(md.contains("`keep`"));
        assert!(md.contains("`wire`"));
    }
}
