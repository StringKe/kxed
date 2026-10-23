//! `#[task(encrypted)]` 的输入与业务检查点写进持久存储前用 `app.key` 派生的 `Crypto` 加密（purpose 是声明名），读出后解开。
//! 持久记录、Cron 模板、后继与 Map child 里都只有密文；显式内存模式不落盘，不加密。

use crate::codec::PayloadError;
use crate::TaskSpec;
use bytes::{BufMut, Bytes, BytesMut};
use kxed_core::crypto::{AppConfig, AppCtxCrypto, CryptoError};
use kxed_core::AppCtx;

/// 密文前缀：CBOR 的首字节不会是 0xFF（break 只出现在不定长项内部），读方据此分辨密文与明文，
/// 声明加上或去掉 `encrypted` 前后写下的记录因此都能执行。
const SEALED: u8 = 0xFF;

/// 擦除声明类型后的加解密入口：`TaskCtx::checkpoint` 只拿得到 runner，经它按声明加密进度。
#[derive(Clone, Copy)]
pub(crate) struct Sealer {
    pub seal: fn(&AppCtx, Bytes, usize) -> Result<Bytes, PayloadError>,
    pub open: fn(&AppCtx, Bytes) -> Result<Bytes, PayloadError>,
}

impl Sealer {
    pub(crate) fn of<T: TaskSpec>() -> Self {
        Self {
            seal: seal::<T>,
            open: open::<T>,
        }
    }
}

/// 密文按声明的输入上限计：超过 `limit` 返回 `TooLarge`，取不到 `app.key` 或取不到随机数返回 `Invalid`。
pub(crate) fn seal<T: TaskSpec>(
    app: &AppCtx,
    plain: Bytes,
    limit: usize,
) -> Result<Bytes, PayloadError> {
    if !T::ENCRYPTED {
        return Ok(plain);
    }
    let crypto = app.crypto().map_err(|_| PayloadError::Invalid)?;
    let token = crypto
        .encrypt(T::NAME, &plain)
        .map_err(|error| match error {
            CryptoError::Random => PayloadError::Invalid,
            _ => PayloadError::TooLarge,
        })?;
    if token.len() >= limit {
        return Err(PayloadError::TooLarge);
    }
    let mut sealed = BytesMut::with_capacity(token.len() + 1);
    sealed.put_u8(SEALED);
    sealed.put_slice(token.as_bytes());
    Ok(sealed.freeze())
}

/// 幂等指纹的输入：加密声明不能用密文（每次不同），也不能用明文的无钥哈希（手机号这类低熵输入可被枚举），
/// 改用 `app.key` 按声明名派生的子密钥对明文做 keyed hash。轮换 `app.key` 后同键重提按新输入对待。
pub(crate) fn identity<T: TaskSpec>(app: &AppCtx, plain: &Bytes) -> Result<Bytes, PayloadError> {
    if !T::ENCRYPTED {
        return Ok(plain.clone());
    }
    let config = app
        .config::<AppConfig>()
        .map_err(|_| PayloadError::Invalid)?;
    let key = config.keys().next().ok_or(PayloadError::Invalid)?;
    let mut subkey = [0; 32];
    key.derive(&format!("kxed.task.fingerprint:{}", T::NAME), &mut subkey);
    let hash = blake3::keyed_hash(&subkey, plain);
    Ok(Bytes::copy_from_slice(hash.as_bytes()))
}

pub(crate) fn is_sealed(payload: &[u8]) -> bool {
    payload.first() == Some(&SEALED)
}

/// 依次按主名与各别名的 purpose 解密，改名后写在 `aliases` 里的旧名照样解得开；都解不开（旧 key 已移出配置、被篡改）
/// 按载荷无法解码处理。明文原样返回。
pub(crate) fn open<T: TaskSpec>(app: &AppCtx, payload: Bytes) -> Result<Bytes, PayloadError> {
    let Some(token) = payload.strip_prefix(&[SEALED]) else {
        return Ok(payload);
    };
    let crypto = app.crypto().map_err(|_| PayloadError::Invalid)?;
    let token = std::str::from_utf8(token).map_err(|_| PayloadError::Invalid)?;
    std::iter::once(T::NAME)
        .chain(T::ALIASES.iter().copied())
        .find_map(|purpose| crypto.decrypt(purpose, token).ok())
        .map(Bytes::from)
        .ok_or(PayloadError::Invalid)
}
