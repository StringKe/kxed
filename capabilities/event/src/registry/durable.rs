//! `#[on(E, durable)]` 订阅者的索引。投递记录只保存持久名字，执行时按名字找回 handler，
//! 所以名字与别名在整个 binary 内必须唯一，启动校验在这里完成。

use super::{DurableOnName, EventOn, OnDelivery};
use kxed_core::plugin::{PluginError, PluginResult};
use std::collections::HashMap;
use std::sync::LazyLock;

static BY_EVENT: LazyLock<HashMap<&'static str, Vec<&'static EventOn>>> = LazyLock::new(|| {
    let mut index: HashMap<&'static str, Vec<&'static EventOn>> = HashMap::new();
    for handler in durable(inventory::iter::<EventOn>.into_iter()) {
        index.entry(handler.event).or_default().push(handler);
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

static NAMES: LazyLock<HashMap<&'static str, &'static DurableOnName>> = LazyLock::new(|| {
    inventory::iter::<DurableOnName>
        .into_iter()
        .map(|name| (name.handler, name))
        .collect()
});

static RENAMED: LazyLock<HashMap<&'static str, &'static str>> =
    LazyLock::new(|| renamed(inventory::iter::<DurableOnName>.into_iter()));

/// 旧名到现名，`aliases` 优先于补 `name` 之前的缺省名字（函数名）。
/// 缺省名字不参与重名校验：两个同名函数都写了 `name` 时它归属不明，两边都不登记，旧记录要靠 `aliases` 接回。
pub(super) fn renamed<'a>(
    names: impl Iterator<Item = &'a DurableOnName>,
) -> HashMap<&'a str, &'a str> {
    let names: Vec<&DurableOnName> = names.collect();
    let mut defaults: HashMap<&str, Option<&str>> = HashMap::new();
    for name in names.iter().filter(|name| name.default != name.handler) {
        defaults
            .entry(name.default)
            .and_modify(|owner| *owner = None)
            .or_insert(Some(name.handler));
    }
    let mut index: HashMap<&str, &str> = defaults
        .into_iter()
        .filter_map(|(default, owner)| Some((default, owner?)))
        .collect();
    for name in &names {
        for alias in name.aliases {
            index.insert(*alias, name.handler);
        }
    }
    index
}

fn durable<'a>(handlers: impl Iterator<Item = &'a EventOn>) -> impl Iterator<Item = &'a EventOn> {
    handlers.filter(|handler| handler.delivery == OnDelivery::Durable)
}

/// Event `name` 的全部 durable 订阅者，按持久名字排序。
#[doc(hidden)]
pub fn durable_subscribers(name: &str) -> &'static [&'static EventOn] {
    BY_EVENT.get(name).map_or(&[], Vec::as_slice)
}

/// 按投递记录里的名字找回 durable 订阅者：先比持久名字，再比 `aliases` 与补 `name` 之前的缺省名字；都不匹配时返回 `None`。
#[doc(hidden)]
pub fn durable_handler(handler: &str) -> Option<&'static EventOn> {
    BY_HANDLER.get(handler).copied().or_else(|| {
        RENAMED
            .get(handler)
            .and_then(|current| BY_HANDLER.get(current).copied())
    })
}

/// 持久名字是否显式写出、带哪些别名；预检报告的 names 段按它列出 durable 订阅者。
#[doc(hidden)]
pub fn durable_name(handler: &str) -> Option<&'static DurableOnName> {
    NAMES.get(handler).copied()
}

#[doc(hidden)]
pub fn has_durable_subscribers() -> bool {
    !BY_HANDLER.is_empty()
}

pub(super) fn validate_unique(handlers: &[&EventOn]) -> PluginResult {
    let mut seen = HashMap::new();
    for handler in durable(handlers.iter().copied()) {
        if let Some(first) = seen.insert(handler.handler, handler.event) {
            return Err(PluginError::message(format!(
                "durable event handler {} is declared twice (for {first} and {}); durable deliveries find their handler by name, so give one of them #[on(.., durable, name = \"..\")]",
                handler.handler, handler.event
            )));
        }
    }
    Ok(())
}

/// 别名与任何持久名字或其他别名重名时，旧记录会落到哪个订阅者就不确定了。
pub(super) fn validate_names<'a>(
    handlers: impl Iterator<Item = &'a EventOn>,
    names: impl Iterator<Item = &'a DurableOnName>,
) -> PluginResult {
    let mut owners: HashMap<&str, &str> = durable(handlers)
        .map(|handler| (handler.handler, handler.handler))
        .collect();
    let mut sources: HashMap<&str, &DurableOnName> = HashMap::new();
    for name in names {
        if let Some(first) = sources.insert(name.handler, name) {
            let fix = if first.explicit || name.explicit {
                "both declarations use the same name, so change one of them"
            } else {
                "durable deliveries find their handler by name, so give one of them #[on(.., durable, name = \"..\")]"
            };
            return Err(PluginError::message(format!(
                "durable event handler {} is declared twice: {} and {}; {fix}",
                name.handler, first.source, name.source
            )));
        }
        if !owners.contains_key(name.handler) {
            return Err(PluginError::message(format!(
                "durable event name registration {} has no #[on(.., durable)] subscriber",
                name.handler
            )));
        }
        for alias in name.aliases {
            if let Some(owner) = owners.insert(*alias, name.handler) {
                return Err(PluginError::message(format!(
                    "durable event handler alias {alias} of {} is already the name or an alias of {owner}; each old name can lead to one subscriber only",
                    name.handler
                )));
            }
        }
    }
    Ok(())
}
