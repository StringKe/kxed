use crate::{Bytes, EventJsonError};
use kxed_core::plugin::{PluginError, PluginResult};
use kxed_core::{AppCtx, FailureClass};
use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;

mod durable;

pub use durable::{durable_handler, durable_name, durable_subscribers, has_durable_subscribers};

pub const MAX_EVENT_REGISTRATIONS: usize = 1024;

/// WebSocket 信封的 `kind` 是前端分辨事件的唯一依据，与宏的 `name` 校验同一上限。
pub const MAX_EVENT_KIND_BYTES: usize = 256;

pub type EventJsonResult = fn(&[u8]) -> Result<Bytes, EventJsonError>;

#[doc(hidden)]
pub struct EventCodecReg {
    pub identity: &'static str,
    /// identity 由 `identity = ".."` 显式写出；为 false 时随 crate 名与类型名变化。
    pub explicit: bool,
    /// 声明所在的 `module_path!()::TypeName`，只用于冲突诊断。
    pub source: &'static str,
    pub kind: &'static str,
    pub version: u32,
    pub codec: [u8; 16],
    pub json: EventJsonResult,
}

inventory::collect!(EventCodecReg);

pub(crate) static EVENT_CODEC_REGISTRY: LazyLock<HashMap<[u8; 16], &'static EventCodecReg>> =
    LazyLock::new(|| {
        inventory::iter::<EventCodecReg>
            .into_iter()
            .map(|registration| (registration.codec, registration))
            .collect()
    });

pub(crate) fn event_codec_registration(codec: &[u8; 16]) -> Option<&'static EventCodecReg> {
    EVENT_CODEC_REGISTRY.get(codec).copied()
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
    /// handler 返回了 `Err`。durable 订阅带 `CallFailure` 分类（没有记录分类的 `AppErr` 5xx 记为 `Indeterminate`），`Settled` 直接进死信、其余重试；其余订阅只记录。
    Failed {
        message: String,
        class: Option<FailureClass>,
    },
}

#[doc(hidden)]
pub type OnFut<'a> = Pin<Box<dyn Future<Output = EventOnOutcome> + Send + 'a>>;
pub type OnCall = for<'a> fn(Bytes, &'a AppCtx) -> OnFut<'a>;

/// `#[on(E)]` 在每个进程各执行一次；`#[on(E, once)]` 只在 emit 所在进程执行一次，
/// 远端帧不投递给它，因此副作用次数与进程数无关。`#[on(E, durable)]` 经持久 Task 执行，
/// 由持久身份（`identity = ".."` 或缺省的 `<crate 名>::fn`）识别。只有 `EachProcess` 会按进程数放大，Task 接纳闸门只对它生效。
#[doc(hidden)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OnDelivery {
    EachProcess,
    Once,
    Durable,
}

#[doc(hidden)]
pub struct EventOn {
    pub identity: &'static str,
    pub version: u32,
    /// durable 订阅的持久身份：`identity = ".."` 显式写出的名字，缺省是 `<crate 名>::fn`。
    pub handler: &'static str,
    pub delivery: OnDelivery,
    pub call: OnCall,
}

inventory::collect!(EventOn);

/// `#[on(E, durable)]` 的命名登记：投递记录里存的名字可以是 `handler`、`aliases` 之一、缺省持久身份 `default` 或声明处路径 `source`。
#[doc(hidden)]
pub struct DurableOnName {
    pub handler: &'static str,
    pub source: &'static str,
    /// 不写 `identity` 时的持久身份 `<crate 名>::fn`；补上 `identity` 之前写下的记录存的是它。
    pub default: &'static str,
    pub explicit: bool,
    pub aliases: &'static [&'static str],
}

inventory::collect!(DurableOnName);

pub(crate) fn validate_events() -> PluginResult {
    // 先查命名登记：同 crate 两个同名函数撞名时，报错要写出两处声明路径。
    durable::validate_names(
        inventory::iter::<EventOn>.into_iter(),
        inventory::iter::<DurableOnName>.into_iter(),
    )?;
    validate_inventory(
        inventory::iter::<EventCodecReg>.into_iter(),
        inventory::iter::<EventOn>.into_iter(),
    )?;
    LazyLock::force(&EVENT_CODEC_REGISTRY);
    Ok(())
}

fn validate_inventory<'a>(
    codecs: impl Iterator<Item = &'a EventCodecReg>,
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

    let mut identities = HashMap::new();
    let mut sources = HashMap::new();
    let mut by_codec = HashMap::new();
    // 覆盖整个二进制的 codec，而不只是显式声明的事件：前端按 kind 分辨，任意两条同名都会混淆。
    let mut by_kind: HashMap<&str, &str> = HashMap::new();
    for registration in codecs {
        validate_identity(registration.identity)?;
        validate_kind(registration)?;
        if registration.codec != __event_codec(registration.identity) {
            return Err(PluginError::message(format!(
                "event codec for {} does not match its full identity",
                registration.identity
            )));
        }
        identities.insert(registration.identity, registration.version);
        if let Some(first) = sources.insert(registration.identity, registration.source) {
            return Err(PluginError::message(format!(
                "event identity {} is declared twice: {first} and {}; give one an explicit identity",
                registration.identity, registration.source
            )));
        }
        if let Some(previous) = by_codec.insert(registration.codec, registration.identity) {
            return Err(PluginError::message(format!(
                "event codec collision between {previous} and {}",
                registration.identity
            )));
        }
        if let Some(previous) = by_kind.insert(registration.kind, registration.identity) {
            return Err(PluginError::message(format!(
                "event kind \"{}\" is used by both {previous} and {}; give one of them #[event(name = \"...\")]",
                registration.kind, registration.identity
            )));
        }
    }

    for handler in &handlers {
        validate_identity(handler.identity)?;
        validate_version(&identities, handler.identity, handler.version, "handler")?;
    }
    durable::validate_unique(&handlers)
}

/// handler 与 codec 的版本必须一致：本机订阅方期待的版本一旦和事件定义
/// 分叉，远端合法帧会被当成版本不匹配整批丢掉，只有启动即失败才看得见。
fn validate_version(
    identities: &HashMap<&'static str, u32>,
    identity: &'static str,
    version: u32,
    role: &str,
) -> PluginResult {
    let Some(declared) = identities.get(identity) else {
        return Err(PluginError::message(format!(
            "event {role} for {identity} has no event codec registration"
        )));
    };
    if *declared != version {
        return Err(PluginError::message(format!(
            "event {role} for {identity} expects version {version} but the event declares {declared}"
        )));
    }
    Ok(())
}

fn validate_identity(identity: &str) -> PluginResult {
    if identity.is_empty() {
        return Err(PluginError::message("event identity must not be empty"));
    }
    if identity.len() > u16::MAX as usize {
        return Err(PluginError::message("event identity exceeds 65535 bytes"));
    }
    Ok(())
}

fn validate_kind(registration: &EventCodecReg) -> PluginResult {
    if registration.kind.is_empty() {
        return Err(PluginError::message(format!(
            "event kind for {} must not be empty",
            registration.identity
        )));
    }
    if registration.kind.len() > MAX_EVENT_KIND_BYTES {
        return Err(PluginError::message(format!(
            "event kind for {} exceeds {MAX_EVENT_KIND_BYTES} bytes",
            registration.identity
        )));
    }
    Ok(())
}

#[doc(hidden)]
pub const fn __event_codec(identity: &str) -> [u8; 16] {
    let mut hash = 0x6c62_272e_07bb_0142_62b8_2175_6295_c58d_u128;
    let bytes = identity.as_bytes();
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
