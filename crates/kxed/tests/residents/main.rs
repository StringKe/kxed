//! 声明了 `#[resident]` 的集成测试。inventory 让声明对同一 binary 的每个 App 可见，
//! 有声明时 Resident hosting 要求 Task 执行，关掉执行、保留 hosting 却要求启动成功的用例因此必须放在另一个 binary。

mod context_direct_calls;
mod drain_withdrawal;
mod facade_compile;
mod failure_class_agreement;
mod handles_limits;
mod hosting_check;
#[cfg(all(feature = "otel", unix))]
mod otel_propagation;
mod resident_drain_window;
mod resident_plugin;
#[cfg(feature = "testing")]
mod resident_ref;
mod resident_shutdown_result;
mod shutdown_budget_matrix;
mod support;
mod task_actor_remote;
mod task_affinity_placement;
mod topic_members_budget;
mod typed_messages;
