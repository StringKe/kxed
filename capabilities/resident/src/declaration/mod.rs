//! `ResidentDecl` 类型擦除声明、启动期校验，与「按 64 位键找到具体
//! `Resident` 类型」的擦除入口（docs/RESIDENT.md 第 2 节）。

use crate::service::inbound::ErasedResident;
use crate::{ResidentIdentity, ResidentRegistrationError};
use kxed_fabric::MAX_PAYLOAD;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock};
use std::time::Duration;

const MAX_NAMESPACE_BYTES: usize = 256;

/// wire 帧头（key + version + `ResidentId` + `reply_limit`）的预留字节：
/// `Resident::MAX_ENCODED_CALL_BYTES` / `MAX_ENCODED_REPLY_BYTES` 必须留出
/// 这部分空间，否则一个刚好顶格的业务 payload 会让整帧超过 `MAX_PAYLOAD`。
const WIRE_HEADER_RESERVE: usize = 512;
const MAX_DECLARED_BYTES: usize = MAX_PAYLOAD - WIRE_HEADER_RESERVE;

/// `#[resident]` 宏产出并通过 `inventory::submit!` 注册的声明；路由字段
/// `#[doc(hidden)]`，业务不直接构造，只经宏展开写入。`erased` 让接收侧在
/// 不知道具体 `Self` 类型的情况下解码、投递、编码回复。
#[doc(hidden)]
pub struct ResidentDecl {
    pub key: u64,
    pub namespace: &'static str,
    /// 声明处的 `module_path!()::TypeName`；只用于把重复 key / namespace 的
    /// 启动期错误定位到具体那两处代码。
    pub type_path: &'static str,
    pub version: u32,
    pub max_call_bytes: usize,
    pub max_reply_bytes: usize,
    pub idle_timeout: Duration,
    pub erased: fn() -> Arc<dyn ErasedResident>,
}

inventory::collect!(ResidentDecl);

impl ResidentDecl {
    fn identity(&self) -> ResidentIdentity {
        ResidentIdentity {
            type_path: self.type_path,
            namespace: self.namespace,
            key: self.key,
        }
    }
}

/// 一条已校验、已实例化的注册记录；`lookup` 是 `service/inbound.rs` 的唯一
/// 消费者。
pub(crate) struct RegisteredResident {
    pub decl: &'static ResidentDecl,
    pub erased: Arc<dyn ErasedResident>,
}

type Registry = HashMap<u64, RegisteredResident>;

static REGISTRY: LazyLock<Result<Registry, ResidentRegistrationError>> = LazyLock::new(|| {
    validate(inventory::iter::<ResidentDecl>)?;
    crate::message::validate_handlers()?;
    Ok(inventory::iter::<ResidentDecl>
        .into_iter()
        .map(|decl| {
            (
                decl.key,
                RegisteredResident {
                    decl,
                    erased: (decl.erased)(),
                },
            )
        })
        .collect())
});

/// 校验全部 `#[resident]` 声明的键、namespace、字节上限与消息登记；结果被缓存，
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
    declarations: impl IntoIterator<Item = &'static ResidentDecl>,
) -> Result<(), ResidentRegistrationError> {
    let mut by_key: HashMap<u64, ResidentIdentity> = HashMap::new();
    let mut by_namespace: HashMap<&'static str, ResidentIdentity> = HashMap::new();
    for decl in declarations {
        validate_one(decl)?;
        let identity = decl.identity();
        if let Some(first) = by_key.insert(decl.key, identity) {
            return Err(ResidentRegistrationError::DuplicateKey {
                key: decl.key,
                first,
                second: identity,
            });
        }
        if let Some(first) = by_namespace.insert(decl.namespace, identity) {
            return Err(ResidentRegistrationError::DuplicateNamespace {
                namespace: decl.namespace,
                first,
                second: identity,
            });
        }
    }
    Ok(())
}

fn validate_one(decl: &ResidentDecl) -> Result<(), ResidentRegistrationError> {
    if !valid_namespace(decl.namespace) {
        return Err(ResidentRegistrationError::InvalidNamespace {
            key: decl.key,
            namespace: decl.namespace,
        });
    }
    if decl.version == 0 {
        return Err(ResidentRegistrationError::InvalidVersion {
            namespace: decl.namespace,
        });
    }
    if decl.max_call_bytes == 0 || decl.max_call_bytes > MAX_DECLARED_BYTES {
        return Err(ResidentRegistrationError::CallBytes {
            namespace: decl.namespace,
            declared: decl.max_call_bytes,
            limit: MAX_DECLARED_BYTES,
        });
    }
    if decl.max_reply_bytes == 0 || decl.max_reply_bytes > MAX_DECLARED_BYTES {
        return Err(ResidentRegistrationError::ReplyBytes {
            namespace: decl.namespace,
            declared: decl.max_reply_bytes,
            limit: MAX_DECLARED_BYTES,
        });
    }
    Ok(())
}

fn valid_namespace(namespace: &str) -> bool {
    !namespace.is_empty()
        && namespace.len() <= MAX_NAMESPACE_BYTES
        && namespace.is_ascii()
        && !namespace.bytes().any(|byte| byte.is_ascii_whitespace())
}

#[cfg(test)]
mod tests;
