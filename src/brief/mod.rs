//! 情境简报模块 (`src/brief/`)
//!
//! 负责将宿主机事实图谱、工程偏好规约与记忆经验三大模块按优先级矩阵
//! 自适应组装为 Agent 开工情境简报。

pub mod assembler;
mod format;
pub mod optimistic;
mod sections;

pub use assembler::{BriefAssembler, BriefOutput, BriefQuality, BriefRequest, estimate_tokens};
pub(crate) use format::{
    is_memory_covered_by_checkpoint, strip_decorative_noise, truncate_clean,
    truncate_to_budget_clean,
};
pub use optimistic::{OptimisticLease, OptimisticLeaseEngine, OptimisticLeaseReport};
