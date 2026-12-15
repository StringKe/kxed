//! 内置运维页的 procedure：队列、死信、请求记录与操作审计日志。权限判定在 `operator`，页面能力由各资源的 `procedures()` 槽位按名字调用。

pub(crate) mod audit_log;
mod dead_letters;
mod operator;
mod queues;
mod requests;
#[cfg(test)]
mod tests;
