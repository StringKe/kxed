//! 内置运维页的 procedure：队列、死信与请求记录。权限判定在 `operator`，页面能力由各资源的 `procedures()` 槽位按名字调用。

mod dead_letters;
mod operator;
mod queues;
mod requests;
