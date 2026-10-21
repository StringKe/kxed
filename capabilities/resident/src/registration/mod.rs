//! `ResidentRegistration` 类型擦除声明、启动期校验，与「按 64 位键找到具体
//! `Resident` 类型」的擦除入口（docs/RESIDENT.md 第 2 节）。

use crate::service::inbound::ErasedResident;
use crate::{DeclaredResident, ResidentRegistrationError};
use kxed_fabric::MAX_PAYLOAD;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const MAX_NAME_BYTES: usize = 256;

/// wire 帧头（key + `ResidentId` + `reply_limit`）的预留字节，顶格的业务载荷加上它仍不超过 `MAX_PAYLOAD`。
const WIRE_HEADER_RESERVE: usize = 512;

/// 一条消息、reply 或业务错误编码后的字节上限，也是 `#[resident]` 省略 `max_call`、`max_reply` 时的缺省值；
/// 声明里写这两个参数只能收紧。
pub const MAX_RESIDENT_MESSAGE_BYTES: usize = MAX_PAYLOAD - WIRE_HEADER_RESERVE;

/// `#[resident]` 宏产出并通过 `inventory::submit!` 注册的声明；路由字段
/// `#[doc(hidden)]`，业务不直接构造，只经宏展开写入。`erased` 让接收侧在
/// 不知道具体 `Self` 类型的情况下解码、投递、编码回复。
#[doc(hidden)]
pub struct ResidentRegistration {
    pub key: u64,
    pub name: &'static str,
    /// 声明处的 `module_path!()::TypeName`；只用于把重名的启动期错误定位到具体那两处代码。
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

/// 一条已校验、已实例化的注册记录；`lookup` 的消费者在 `service/inbound`。
pub(crate) struct RegisteredResident {
    pub erased: Arc<dyn ErasedResident>,
}

type Registry = HashMap<u64, RegisteredResident>;

static REGISTRY: LazyLock<Result<Registry, ResidentRegistrationError>> = LazyLock::new(|| {
    validate(inventory::iter::<ResidentRegistration>)?;
    crate::message::validate_handlers()?;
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

/// 校验全部 `#[resident]` 声明的键、名字、字节上限与消息登记；结果被缓存，
/// 多次调用返回同一结论，不重复扫描 inventory。
pub fn validate_residents() -> Result<(), ResidentRegistrationError> {
    REGISTRY.as_ref().map(drop).map_err(Clone::clone)
}

/// `service/inbound` 的键分发入口：校验失败时返回 `None`，与「键未注册」同样回 `NotRegistered`，
/// 调用方按 handler 未执行处理，等 owner 换成认识这个键的版本后重发；启动期配置错误不变成运行期 panic。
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
