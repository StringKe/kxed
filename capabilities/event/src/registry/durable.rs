//! `#[on(E, durable)]` 订阅者的索引。投递记录只保存 handler 名，执行时按名字找回 handler，
//! 所以 handler 名在整个 binary 内必须唯一，启动校验在这里完成。

use super::{EventOn, OnDelivery};
use kxed_core::plugin::{PluginError, PluginResult};
use std::collections::HashMap;
use std::sync::LazyLock;

static BY_IDENTITY: LazyLock<HashMap<&'static str, Vec<&'static EventOn>>> = LazyLock::new(|| {
    let mut index: HashMap<&'static str, Vec<&'static EventOn>> = HashMap::new();
    for handler in durable(inventory::iter::<EventOn>.into_iter()) {
        index.entry(handler.identity).or_default().push(handler);
    }
    for handlers in index.values_mut() {
        handlers.sort_by_key(|handler| handler.handler);
    }
    index
});

static BY_HANDLER: LazyLock<HashMap<&'static str, &'static EventOn>> = LazyLock::new(|| {
    durable(inventory::iter::<EventOn>.into_iter())
        .map(|handler| (handler.handler, handler))
        .collect()
});

fn durable<'a>(handlers: impl Iterator<Item = &'a EventOn>) -> impl Iterator<Item = &'a EventOn> {
    handlers.filter(|handler| handler.delivery == OnDelivery::Durable)
}

/// `identity` 的全部 durable 订阅者，按 handler 名排序。
#[doc(hidden)]
pub fn durable_subscribers(identity: &str) -> &'static [&'static EventOn] {
    BY_IDENTITY.get(identity).map_or(&[], Vec::as_slice)
}

/// 按投递记录里的 handler 名找回 durable 订阅者；改名或删除后返回 `None`。
#[doc(hidden)]
pub fn durable_handler(handler: &str) -> Option<&'static EventOn> {
    BY_HANDLER.get(handler).copied()
}

#[doc(hidden)]
pub fn has_durable_subscribers() -> bool {
    !BY_HANDLER.is_empty()
}

pub(super) fn validate_unique<'a>(handlers: &[&'a EventOn]) -> PluginResult {
    let mut seen = HashMap::new();
    for handler in durable(handlers.iter().copied()) {
        if let Some(first) = seen.insert(handler.handler, handler.identity) {
            return Err(PluginError::message(format!(
                "durable event handler {} is declared twice (for {first} and {}); durable deliveries find their handler by name, so give one of them a different function name",
                handler.handler, handler.identity
            )));
        }
    }
    Ok(())
}
