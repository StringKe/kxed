use crate::{Bytes, Event, EventJsonError};
use kxed_core::plugin::{PluginError, PluginResult};
use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::pin::Pin;
use std::sync::LazyLock;

pub const MAX_EVENT_REGISTRATIONS: usize = 1024;

pub type EventJson = fn(&[u8]) -> Option<Bytes>;
pub type EventJsonResult = fn(&[u8]) -> Result<Bytes, EventJsonError>;

#[doc(hidden)]
pub struct EventCodecReg {
    pub identity: &'static str,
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EventOnOutcome {
    Handled,
    DecodeRejected,
}

#[doc(hidden)]
pub type OnFut = Pin<Box<dyn Future<Output = EventOnOutcome> + Send>>;
pub type OnCall = fn(Bytes) -> OnFut;

#[doc(hidden)]
pub struct EventOn {
    pub identity: &'static str,
    pub version: u32,
    pub call: OnCall,
}

inventory::collect!(EventOn);

#[derive(Default)]
pub struct Events {
    registered: Vec<(&'static str, u32)>,
}

impl Events {
    pub fn register<E: Event>(&mut self) -> &mut Self {
        self.registered.push((E::IDENTITY, E::VERSION));
        self
    }

    pub fn add<E: Event>(&mut self, _event: E) -> &mut Self {
        self.register::<E>()
    }
}

pub(crate) fn validate_events(events: &Events) -> PluginResult {
    validate_inventory(
        events.registered.iter().copied(),
        inventory::iter::<EventCodecReg>.into_iter(),
        inventory::iter::<EventOn>.into_iter(),
    )?;
    LazyLock::force(&EVENT_CODEC_REGISTRY);
    Ok(())
}

fn validate_inventory<'a>(
    declarations: impl Iterator<Item = (&'static str, u32)>,
    codecs: impl Iterator<Item = &'a EventCodecReg>,
    handlers: impl Iterator<Item = &'a EventOn>,
) -> PluginResult {
    let declarations = declarations.collect::<Vec<_>>();
    let codecs = codecs.collect::<Vec<_>>();
    let handlers = handlers.collect::<Vec<_>>();
    for (kind, count) in [
        ("declarations", declarations.len()),
        ("codecs", codecs.len()),
        ("handlers", handlers.len()),
    ] {
        if count > MAX_EVENT_REGISTRATIONS {
            return Err(PluginError::message(format!(
                "event {kind} exceed the {MAX_EVENT_REGISTRATIONS} registration limit"
            )));
        }
    }

    let mut identities = HashMap::new();
    let mut by_codec = HashMap::new();
    for registration in codecs {
        validate_identity(registration.identity)?;
        if registration.codec != __event_codec(registration.identity) {
            return Err(PluginError::message(format!(
                "event codec for {} does not match its full identity",
                registration.identity
            )));
        }
        if identities
            .insert(registration.identity, registration.version)
            .is_some()
        {
            return Err(PluginError::message(format!(
                "event {} has duplicate codec registrations",
                registration.identity
            )));
        }
        if let Some(previous) = by_codec.insert(registration.codec, registration.identity) {
            return Err(PluginError::message(format!(
                "event codec collision between {previous} and {}",
                registration.identity
            )));
        }
    }

    let mut declared = HashSet::new();
    for (identity, version) in declarations {
        validate_identity(identity)?;
        if !declared.insert(identity) {
            return Err(PluginError::message(format!(
                "event {identity} is declared more than once"
            )));
        }
        validate_version(&identities, identity, version, "declaration")?;
    }
    for handler in handlers {
        validate_identity(handler.identity)?;
        validate_version(&identities, handler.identity, handler.version, "handler")?;
    }
    Ok(())
}

/// 声明、handler 与 codec 三处版本必须一致：本机订阅方期待的版本一旦和事件定义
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
mod tests {
    use super::*;

    fn json(_bytes: &[u8]) -> Result<Bytes, EventJsonError> {
        Ok(Bytes::new())
    }

    fn call(_bytes: Bytes) -> OnFut {
        Box::pin(async { EventOnOutcome::Handled })
    }

    #[test]
    fn validation_rejects_duplicate_declarations_and_unknown_handlers() {
        let codec = EventCodecReg {
            identity: "crate::Known",
            version: 2,
            codec: __event_codec("crate::Known"),
            json,
        };
        let unknown = EventOn {
            identity: "crate::Unknown",
            version: 2,
            call,
        };
        let stale = EventOn {
            identity: "crate::Known",
            version: 1,
            call,
        };
        assert!(validate_inventory(
            [("crate::Known", 2), ("crate::Known", 2)].into_iter(),
            [&codec].into_iter(),
            [].into_iter(),
        )
        .is_err());
        assert!(validate_inventory(
            [("crate::Known", 2)].into_iter(),
            [&codec].into_iter(),
            [&unknown].into_iter(),
        )
        .is_err());
        assert!(validate_inventory(
            [("crate::Known", 2)].into_iter(),
            [&codec].into_iter(),
            [&stale].into_iter(),
        )
        .is_err());
        assert!(validate_inventory(
            [("crate::Known", 1)].into_iter(),
            [&codec].into_iter(),
            [].into_iter(),
        )
        .is_err());
        assert!(validate_inventory(
            [("crate::Known", 2)].into_iter(),
            [&codec].into_iter(),
            [&EventOn {
                identity: "crate::Known",
                version: 2,
                call,
            }]
            .into_iter(),
        )
        .is_ok());
    }
}
