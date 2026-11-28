use crate::event::{Bytes, EventJsonError};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{AppCtx, FailureClass};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;

mod durable;

pub use durable::{durable_handler, durable_name, durable_subscribers, has_durable_subscribers};

pub const MAX_EVENT_REGISTRATIONS: usize = 1024;

/// name 同时是 WebSocket 信封的 `kind`，与宏的 `name` 校验同一上限。
pub const MAX_EVENT_NAME_BYTES: usize = 256;

pub type EventJsonResult = fn(&[u8]) -> Result<Bytes, EventJsonError>;

#[doc(hidden)]
pub struct EventCodecRegistration {
    /// 跨进程声明名与 WebSocket `kind`，缺省是类型名。
    pub name: &'static str,
    /// name 由 `name = ".."` 显式写出；为 false 时随类型名变化。
    pub explicit: bool,
    /// 声明所在的 `module_path!()::TypeName`，只用于冲突诊断。
    pub source: &'static str,
    pub codec: [u8; 16],
    pub json: EventJsonResult,
}

inventory::collect!(EventCodecRegistration);

pub(crate) static EVENT_CODEC_REGISTRY: LazyLock<
    HashMap<[u8; 16], &'static EventCodecRegistration>,
> = LazyLock::new(|| {
    inventory::iter::<EventCodecRegistration>
        .into_iter()
        .map(|registration| (registration.codec, registration))
        .collect()
});

pub(crate) fn event_codec_registration(
    codec: &[u8; 16],
) -> Option<&'static EventCodecRegistration> {
    EVENT_CODEC_REGISTRY.get(codec).copied()
}

/// 按名字取回本 binary 声明的 Event 名；持久记录只存名字，重新发布要用声明处的 `&'static str`。
#[doc(hidden)]
pub fn declared_event(name: &str) -> Option<&'static str> {
    event_codec_registration(&__event_codec(name))
        .map(|registration| registration.name)
        .filter(|declared| *declared == name)
}

#[doc(hidden)]
pub fn event_json_from_parts(codec: &[u8; 16], body: &[u8]) -> Result<Bytes, EventJsonError> {
    let registration = event_codec_registration(codec).ok_or(EventJsonError::MissingCodec)?;
    (registration.json)(body)
}

#[doc(hidden)]
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum EventOnOutcome {
    Handled,
    DecodeRejected,
    /// handler 返回了 `Err`。durable 订阅带 `CallFailure::class()`，`Settled` 直接进死信、其余重试；其余订阅只记录。
    Failed {
        message: String,
        class: Option<FailureClass>,
    },
}

#[doc(hidden)]
pub type OnFuture<'a> = Pin<Box<dyn Future<Output = EventOnOutcome> + Send + 'a>>;
/// durable 投递所在 Task 的上下文；kxed-event 不依赖 kxed-task，由订阅展开按写出的 `&TaskCtx` 类型取回。
#[doc(hidden)]
pub type DeliveryTask = dyn std::any::Any + Send + Sync;
#[doc(hidden)]
pub type OnCall = for<'a> fn(Bytes, &'a AppCtx, Option<&'a DeliveryTask>) -> OnFuture<'a>;

/// `#[on(E)]` 只在 emit 所在进程执行一次，远端帧不投递给它；`#[on(E, every_process)]` 在每个进程各执行一次，只有它按进程数放大，Task 接纳闸门只对它生效。`#[on(E, durable)]` 经持久 Task 执行，由 name 识别。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OnDelivery {
    #[default]
    Once,
    EveryProcess,
    Durable,
}

#[doc(hidden)]
pub struct EventOn {
    /// 所订阅 Event 的 name。
    pub event: &'static str,
    /// durable 订阅的持久名字（`name = ".."` 或缺省的函数名）；其余订阅是声明处路径，只进日志。
    pub handler: &'static str,
    pub delivery: OnDelivery,
    pub call: OnCall,
}

inventory::collect!(EventOn);

/// `#[on(E, durable)]` 的命名登记：投递记录里存的名字可以是 `handler`、`aliases` 之一或缺省名字 `default`。
#[doc(hidden)]
pub struct DurableOnName {
    pub handler: &'static str,
    /// 声明处路径，只用于重名诊断。
    pub source: &'static str,
    /// 不写 `name` 时的持久名字，即函数名；补上 `name` 之前写下的记录存的是它。
    pub default: &'static str,
    pub explicit: bool,
    pub aliases: &'static [&'static str],
}

inventory::collect!(DurableOnName);

pub(crate) fn validate_events() -> PluginResult {
    // 先查命名登记：两个同名函数撞名时，报错要写出两处声明路径。
    durable::validate_names(
        inventory::iter::<EventOn>.into_iter(),
        inventory::iter::<DurableOnName>.into_iter(),
    )?;
    validate_inventory(
        inventory::iter::<EventCodecRegistration>.into_iter(),
        inventory::iter::<EventOn>.into_iter(),
    )?;
    LazyLock::force(&EVENT_CODEC_REGISTRY);
    Ok(())
}

fn validate_inventory<'a>(
    codecs: impl Iterator<Item = &'a EventCodecRegistration>,
    handlers: impl Iterator<Item = &'a EventOn>,
) -> PluginResult {
    let codecs = codecs.collect::<Vec<_>>();
    let handlers = handlers.collect::<Vec<_>>();
    for (kind, count) in [("codecs", codecs.len()), ("handlers", handlers.len())] {
        if count > MAX_EVENT_REGISTRATIONS {
            return Err(PluginError::message(format!(
                "event {kind} exceed the {MAX_EVENT_REGISTRATIONS} registration limit"
            )));
        }
    }

    let mut sources: HashMap<&str, &str> = HashMap::new();
    let mut by_codec = HashMap::new();
    for registration in codecs {
        validate_name(registration.name, registration.source)?;
        if registration.codec != __event_codec(registration.name) {
            return Err(PluginError::message(format!(
                "event codec for {} does not match its name",
                registration.name
            )));
        }
        if let Some(first) = sources.insert(registration.name, registration.source) {
            return Err(PluginError::message(format!(
                "event name \"{}\" is declared twice: {first} and {}; give one of them #[event(name = \"..\")]",
                registration.name, registration.source
            )));
        }
        if let Some(previous) = by_codec.insert(registration.codec, registration.name) {
            return Err(PluginError::message(format!(
                "event codec collision between {previous} and {}; give one of them #[event(name = \"..\")]",
                registration.name
            )));
        }
    }

    let declared: HashSet<&str> = sources.keys().copied().collect();
    for handler in &handlers {
        if !declared.contains(handler.event) {
            return Err(PluginError::message(format!(
                "event subscriber {} listens to {} but no #[event] declares that name",
                handler.handler, handler.event
            )));
        }
    }
    durable::validate_unique(&handlers)
}

fn validate_name(name: &str, source: &str) -> PluginResult {
    if name.is_empty() {
        return Err(PluginError::message(format!(
            "event name of {source} must not be empty"
        )));
    }
    if name.len() > MAX_EVENT_NAME_BYTES {
        return Err(PluginError::message(format!(
            "event name of {source} exceeds {MAX_EVENT_NAME_BYTES} bytes; write a shorter #[event(name = \"..\")]"
        )));
    }
    Ok(())
}

#[doc(hidden)]
pub const fn __event_codec(name: &str) -> [u8; 16] {
    let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    let bytes = name.as_bytes();
    let mut offset = 0;
    while offset < bytes.len() {
        hash ^= bytes[offset] as u128;
        hash = hash.wrapping_mul(0x0000_0000_0100_0000_0000_0000_0000_013b_u128);
        offset += 1;
    }
    hash.to_le_bytes()
}

#[cfg(test)]
mod tests;
