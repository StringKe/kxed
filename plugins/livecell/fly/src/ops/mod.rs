//! 运维页面：Task 队列、死信与请求记录。Fly 不依赖 kxed-task 与 kxed-plugin-inspect，数据经 [`QueueAdmin`] 与 [`RequestLog`] 取得，
//! 由 kxed facade 注入。页面只对 `Operators` 登记的运维开放，判定在 `gate.rs`，每个运维页面复用同一个判定。

mod admin;
mod dead_letters;
mod gate;
mod inspect;
mod queues;
mod requests;
#[cfg(test)]
mod tests;

pub use admin::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
pub use dead_letters::DeadLettersResource;
pub use inspect::InspectResource;
pub use queues::QueuesResource;
pub use requests::{InspectedLog, InspectedRequest, InspectedStatement, RequestLog};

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
