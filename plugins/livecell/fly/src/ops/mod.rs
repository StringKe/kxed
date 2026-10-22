//! 运维页面：Task 队列与死信。Fly 不依赖 kxed-task，数据经 [`QueueAdmin`] 取得；kxed facade 在 `livecell-fly` 下用 `TaskService` 实现它。
//! 页面只对 `Operators` 登记的运维开放，判定在 `gate.rs`，之后加入的运维页面复用同一个判定。

mod admin;
mod dead_letters;
mod gate;
mod queues;
#[cfg(test)]
mod tests;

pub use admin::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
pub use dead_letters::DeadLettersResource;
pub use queues::QueuesResource;

use kxed_livecell_sdui::Viewer;

/// 每次写入成功后记一条，谁在什么时候暂停了队列、重放或清除了哪些死信，日志里查得到。
fn log_write(viewer: &Viewer, action: &'static str, targets: &[&str]) {
    tracing::info!(
        target: "kxed::livecell",
        action,
        guard = viewer.guard(),
        subject = viewer.subject(),
        targets = targets.join(","),
        "Fly ops page write"
    );
}
