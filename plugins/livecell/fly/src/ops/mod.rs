//! 运维页面：Task 队列、死信与请求记录。Fly 不依赖 kxed-task 与 kxed-plugin-inspect，数据经 [`QueueAdmin`] 与 [`RequestLog`] 取得，由 kxed facade 注入，页面经 `procedures()` 槽位调用宿主 procedure；本页范围只由 `Operators` 登记的运维动作显示与否决定，判定在 `gate.rs`。

mod admin;
mod dead_letters;
mod gate;
mod queues;
mod request_log;
mod requests;
#[cfg(test)]
mod tests;

pub use admin::{DeadLetter, DeadLetterPage, QueueAdmin, QueueStatus};
pub use dead_letters::DeadLettersResource;
pub use queues::QueuesResource;
pub use request_log::{InspectedLog, InspectedRequest, InspectedStatement, RequestLog};
pub use requests::RequestsResource;
