//! `ResidentDecl` 类型擦除声明与启动期校验。

use crate::ResidentRegistrationError;
use kxed_fabric::{KIND_RESERVED, MAX_PAYLOAD};
use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

const MAX_NAMESPACE_BYTES: usize = 256;

/// `#[resident]` 宏产出并通过 `inventory::submit!` 注册的声明；路由字段
/// `#[doc(hidden)]`，业务不直接构造，只经宏展开写入。
#[doc(hidden)]
pub struct ResidentDecl {
    pub kind: u16,
    pub namespace: &'static str,
    pub version: u32,
    pub max_call_bytes: usize,
    pub max_reply_bytes: usize,
    pub idle_timeout: Duration,
}

inventory::collect!(ResidentDecl);

static RESIDENTS: LazyLock<Result<(), ResidentRegistrationError>> =
    LazyLock::new(|| validate(inventory::iter::<ResidentDecl>));

/// 校验全部 `#[resident]` 声明的 kind、namespace 与字节上限；结果被缓存，
/// 多次调用返回同一结论，不重复扫描 inventory。
pub fn validate_residents() -> Result<(), ResidentRegistrationError> {
    RESIDENTS.clone()
}

fn validate(
    declarations: impl IntoIterator<Item = &'static ResidentDecl>,
) -> Result<(), ResidentRegistrationError> {
    let mut by_kind: HashMap<u16, &'static str> = HashMap::new();
    let mut namespaces: HashSet<&'static str> = HashSet::new();
    for decl in declarations {
        validate_one(decl)?;
        if let Some(first) = by_kind.insert(decl.kind, decl.namespace) {
            return Err(ResidentRegistrationError::DuplicateKind {
                kind: decl.kind,
                first,
                second: decl.namespace,
            });
        }
        if !namespaces.insert(decl.namespace) {
            return Err(ResidentRegistrationError::DuplicateNamespace {
                namespace: decl.namespace,
            });
        }
    }
    Ok(())
}

fn validate_one(decl: &ResidentDecl) -> Result<(), ResidentRegistrationError> {
    if decl.kind <= KIND_RESERVED {
        return Err(ResidentRegistrationError::ReservedKind {
            kind: decl.kind,
            namespace: decl.namespace,
        });
    }
    if !valid_namespace(decl.namespace) {
        return Err(ResidentRegistrationError::InvalidNamespace {
            kind: decl.kind,
            namespace: decl.namespace,
        });
    }
    if decl.max_call_bytes == 0 || decl.max_call_bytes > MAX_PAYLOAD {
        return Err(ResidentRegistrationError::CallBytes {
            namespace: decl.namespace,
            declared: decl.max_call_bytes,
            limit: MAX_PAYLOAD,
        });
    }
    if decl.max_reply_bytes == 0 || decl.max_reply_bytes > MAX_PAYLOAD {
        return Err(ResidentRegistrationError::ReplyBytes {
            namespace: decl.namespace,
            declared: decl.max_reply_bytes,
            limit: MAX_PAYLOAD,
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
