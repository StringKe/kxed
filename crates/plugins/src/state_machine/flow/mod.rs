//! 基于业务状态机的多步骤流程：步骤落库、失败停在原地、人工续跑与单执行者租约。
//! 运行与步骤记录存进 [`crate::state_machine`] 的实例数据，复用其存储、乐观锁与审计历史。

mod definition;
mod drive;
mod error;
mod expand;
mod machine;
mod model;
mod runner;
#[cfg(test)]
mod tests;

pub use definition::{ChildSteps, FlowBuilder, FlowDefinition, StepCtx, StepDone, StepFailure};
pub use error::FlowError;
pub use model::{FlowData, FlowSnapshot, Lease, RunStatus, StepEffect, StepRecord, StepStatus};
pub use runner::Flow;
