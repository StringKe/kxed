//! `ResidentRegistration` 类型擦除声明注册表与启动期冲突校验。

use crate::fabric::MAX_PAYLOAD;
use crate::resident::service::inbound::ErasedResident;
use crate::resident::{DeclaredResident, ResidentRegistrationError};
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const MAX_NAME_BYTES: usize = 256;

/// 跨节点调用帧头部（类型键、`ResidentId` 与 `reply_limit`）预留字节数。
const WIRE_HEADER_RESERVE: usize = 512;

/// 单条消息、应答或业务错误编码后的字节上限，亦作为 `#[resident]` 省略 `max_call` 与 `max_reply` 时的默认值。
pub const MAX_RESIDENT_MESSAGE_BYTES: usize = MAX_PAYLOAD - WIRE_HEADER_RESERVE;

/// `#[resident]` 过程宏通过 `inventory::submit!` 提交的类型擦除实体声明。
#[doc(hidden)]
pub struct ResidentRegistration {
    pub key: u64,
    pub name: &'static str,
    pub type_path: &'static str,
    pub max_call_bytes: usize,
    pub max_reply_bytes: usize,
    pub idle_timeout: Duration,
    pub erased: fn() -> Arc<dyn ErasedResident>,
}

inventory::collect!(ResidentRegistration);

impl ResidentRegistration {
    fn declared(&self) -> DeclaredResident {
        DeclaredResident {
            type_path: self.type_path,
            name: self.name,
            key: self.key,
        }
    }
}

pub(crate) struct RegisteredResident {
    pub erased: Arc<dyn ErasedResident>,
}

type Registry = HashMap<u64, RegisteredResident>;

static REGISTRY: LazyLock<Result<Registry, ResidentRegistrationError>> = LazyLock::new(|| {
    validate(inventory::iter::<ResidentRegistration>)?;
    crate::resident::message::validate_handlers()?;
    Ok(inventory::iter::<ResidentRegistration>
        .into_iter()
        .map(|registration| {
            (
                registration.key,
                RegisteredResident {
                    erased: (registration.erased)(),
                },
            )
        })
        .collect())
});

/// 校验进程内全部 `#[resident]` 与 `#[handles]` 声明的名称、键唯一性及字节上限，并缓存校验结论。
pub fn validate_residents() -> Result<(), ResidentRegistrationError> {
    REGISTRY.as_ref().map(drop).map_err(Clone::clone)
}

/// 按 64 位类型键查找已注册的类型擦除分派器；未注册或注册表校验未通过时返回 `None`。
pub(crate) fn lookup(key: u64) -> Option<&'static RegisteredResident> {
    REGISTRY
        .as_ref()
        .ok()
        .and_then(|registry| registry.get(&key))
}

fn validate(
    registrations: impl IntoIterator<Item = &'static ResidentRegistration>,
) -> Result<(), ResidentRegistrationError> {
    let mut by_key: HashMap<u64, DeclaredResident> = HashMap::new();
    let mut by_name: HashMap<&'static str, DeclaredResident> = HashMap::new();
    for registration in registrations {
        validate_one(registration)?;
        let declared = registration.declared();
        if let Some(first) = by_name.insert(registration.name, declared) {
            return Err(ResidentRegistrationError::DuplicateName {
                name: registration.name,
                first,
                second: declared,
            });
        }
        if let Some(first) = by_key.insert(registration.key, declared) {
            return Err(ResidentRegistrationError::DuplicateKey {
                key: registration.key,
                first,
                second: declared,
            });
        }
    }
    Ok(())
}

fn validate_one(registration: &ResidentRegistration) -> Result<(), ResidentRegistrationError> {
    if !valid_name(registration.name) {
        return Err(ResidentRegistrationError::InvalidName {
            key: registration.key,
            name: registration.name,
        });
    }
    if registration.max_call_bytes == 0 || registration.max_call_bytes > MAX_RESIDENT_MESSAGE_BYTES
    {
        return Err(ResidentRegistrationError::CallBytes {
            name: registration.name,
            declared: registration.max_call_bytes,
            limit: MAX_RESIDENT_MESSAGE_BYTES,
        });
    }
    if registration.max_reply_bytes == 0
        || registration.max_reply_bytes > MAX_RESIDENT_MESSAGE_BYTES
    {
        return Err(ResidentRegistrationError::ReplyBytes {
            name: registration.name,
            declared: registration.max_reply_bytes,
            limit: MAX_RESIDENT_MESSAGE_BYTES,
        });
    }
    Ok(())
}

fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= MAX_NAME_BYTES
        && name.is_ascii()
        && !name.bytes().any(|byte| byte.is_ascii_whitespace())
}

#[cfg(test)]
mod tests;
