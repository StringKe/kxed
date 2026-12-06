use super::key::{AppKey, AppKeyRing, KEY_ID_BYTES};
use crate::{call_failure_error_of, AppErr, CallFailure, FailureClass, StatusCode};
use aes_gcm::aead::{Aead, Payload};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use secrecy::zeroize::Zeroizing;
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::fmt;

const VERSION: u8 = 1;
const NONCE_BYTES: usize = 12;
const HEADER_BYTES: usize = 1 + KEY_ID_BYTES;
const TAG_BYTES: usize = 16;
pub(super) const SEALED_OVERHEAD: usize = HEADER_BYTES + NONCE_BYTES + TAG_BYTES;
const PURPOSE_CONTEXT: &[u8] = b"kxed encrypt purpose v1:";
/// base64url 密文的长度上限：解密先比长度再解码，超长输入不分配缓冲、不做 AES-GCM；加密产出超过它时直接拒绝，往返不会断。
pub(super) const MAX_CIPHERTEXT_BYTES: usize = 65_536;

/// 应用级对称加密：AES-256-GCM，输出 base64url（版本、密钥编号、随机 nonce、密文与认证标签），每次加解密都带用途。
/// 只用当前 `app.key` 加密；解密按密钥编号在当前与 `app.previous_keys` 中找，轮换期间轮换前密文仍可读。
#[derive(Clone, Debug)]
pub struct Crypto {
    keys: AppKeyRing,
}

/// 解密失败不区分密钥不对与内容被改，调用方不能据此试探密钥。
#[derive(Debug)]
#[non_exhaustive]
pub enum CryptoError {
    /// 不是本框架输出的格式：base64、版本或长度不对。
    Malformed,
    /// 没有一把已配置的密钥能通过认证：被篡改、绑定的上下文不同，或加密它的密钥已移出配置。
    Invalid,
    /// 认证通过，但明文不能按请求的类型解码。
    Decode(String),
    /// 序列化明文失败。
    Encode(String),
    /// 取不到系统随机数。
    Random,
}

impl fmt::Display for CryptoError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Malformed => formatter.write_str("encrypted payload is malformed"),
            Self::Invalid => formatter.write_str("encrypted payload failed authentication"),
            Self::Decode(error) => {
                write!(formatter, "decrypted payload cannot be decoded: {error}")
            }
            Self::Encode(error) => write!(formatter, "payload cannot be encoded: {error}"),
            Self::Random => formatter.write_str("system random number generator is unavailable"),
        }
    }
}

impl std::error::Error for CryptoError {}

impl CallFailure for CryptoError {
    fn code(&self) -> &'static str {
        match self {
            Self::Malformed | Self::Invalid | Self::Decode(_) => "decrypt_failed",
            Self::Encode(_) => "encrypt_failed",
            Self::Random => "random_unavailable",
        }
    }

    fn class(&self) -> FailureClass {
        match self {
            Self::Random => FailureClass::NotExecuted,
            _ => FailureClass::Settled,
        }
    }
}

/// 解密的是外部送来的字节，失败是请求错误：400、code `decrypt_failed`；序列化失败 500，取不到随机数 503，都不带原文。
impl From<CryptoError> for AppErr {
    #[track_caller]
    fn from(error: CryptoError) -> Self {
        match error {
            CryptoError::Malformed | CryptoError::Invalid | CryptoError::Decode(_) => {
                AppErr::new(StatusCode::BAD_REQUEST, "invalid encrypted payload")
                    .with_code(error.code())
                    .with_failure(&error)
            }
            CryptoError::Random => call_failure_error_of(&error, StatusCode::SERVICE_UNAVAILABLE),
            CryptoError::Encode(_) => AppErr::internal(&error)
                .with_code(error.code())
                .with_failure(&error),
        }
    }
}

impl Crypto {
    pub fn new(key: AppKey) -> Self {
        Self {
            keys: AppKeyRing::new(key, None),
        }
    }

    /// 追加一把只用于解密的轮换前密钥，对应配置 `app.previous_keys`。
    #[must_use]
    pub fn with_previous(self, key: AppKey) -> Self {
        Self {
            keys: self.keys.with_previous(key),
        }
    }

    pub(super) fn from_keyring(keys: AppKeyRing) -> Self {
        Self { keys }
    }

    /// `purpose` 进认证数据，与 `Signer::sign_token` 的 `purpose` 同一写法：邀请载荷的密文贴到重置密码或另一列上解不开。
    pub fn encrypt(&self, purpose: &str, plaintext: &[u8]) -> Result<String, CryptoError> {
        self.seal(plaintext, &purpose_context(purpose))
    }

    /// 只有加密时的同一个 `purpose` 解得开，用途不同与被篡改一样返回 [`CryptoError::Invalid`]。
    pub fn decrypt(&self, purpose: &str, token: &str) -> Result<Vec<u8>, CryptoError> {
        self.open(token, &purpose_context(purpose))
    }

    pub fn encrypt_string(&self, purpose: &str, plaintext: &str) -> Result<String, CryptoError> {
        self.encrypt(purpose, plaintext.as_bytes())
    }

    pub fn decrypt_string(&self, purpose: &str, token: &str) -> Result<String, CryptoError> {
        String::from_utf8(self.decrypt(purpose, token)?)
            .map_err(|error| CryptoError::Decode(error.to_string()))
    }

    pub fn encrypt_json<T: Serialize + ?Sized>(
        &self,
        purpose: &str,
        value: &T,
    ) -> Result<String, CryptoError> {
        let plaintext = Zeroizing::new(
            serde_json::to_vec(value).map_err(|error| CryptoError::Encode(error.to_string()))?,
        );
        self.encrypt(purpose, &plaintext)
    }

    pub fn decrypt_json<T: DeserializeOwned>(
        &self,
        purpose: &str,
        token: &str,
    ) -> Result<T, CryptoError> {
        serde_json::from_slice(&self.decrypt(purpose, token)?)
            .map_err(|error| CryptoError::Decode(error.to_string()))
    }

    /// 使用当前 `app.key` 的 HKDF 字段子密钥加密敏感字符串，输出 `kxed:v1:...`。
    pub fn encrypt_secret(&self, plaintext: &str) -> Result<String, CryptoError> {
        super::secret::encrypt_secret(self.keys.current(), plaintext)
    }

    /// 解密 `kxed:v1:...` 密文；按 `app.key` -> `app.previous_keys` 顺序尝试以支持平滑轮换。
    pub fn decrypt_secret(&self, ciphertext: &str) -> Result<String, CryptoError> {
        super::secret::decrypt_secret_with_keys(self.keys.all(), ciphertext, b"")
    }

    /// 带 AAD 加密敏感字符串，输出 `kxed:v1:...`。
    pub fn encrypt_secret_with_aad(
        &self,
        plaintext: &str,
        aad: &[u8],
    ) -> Result<String, CryptoError> {
        super::secret::encrypt_secret_with_aad(self.keys.current(), plaintext, aad)
    }

    /// 带 AAD 解密 `kxed:v1:...` 密文，按 `app.key` -> `app.previous_keys` 顺序尝试。
    pub fn decrypt_secret_with_aad(
        &self,
        ciphertext: &str,
        aad: &[u8],
    ) -> Result<String, CryptoError> {
        super::secret::decrypt_secret_with_keys(self.keys.all(), ciphertext, aad)
    }

    /// 校验密文 header 的版本字节与密钥编号：合法格式且不是当前加密版本或不是当前主密钥时返回 `true`，
    /// 便于业务在读取旧密文后用当前主密钥重加密迁移；非法格式或已是最新主密钥返回 `false`。
    pub fn needs_reencrypt(&self, token: &str) -> bool {
        if token.len() > MAX_CIPHERTEXT_BYTES {
            return false;
        }
        let Ok(bytes) = URL_SAFE_NO_PAD.decode(token) else {
            return false;
        };
        if bytes.len() < SEALED_OVERHEAD {
            return false;
        }
        bytes[0] != VERSION || bytes[1..HEADER_BYTES] != self.keys.current().id()[..]
    }

    /// `context` 进认证数据不进密文：同一明文换一个上下文（例如另一个 cookie 名）就解不开。
    pub(super) fn seal(&self, plaintext: &[u8], context: &[u8]) -> Result<String, CryptoError> {
        if ((SEALED_OVERHEAD + plaintext.len()) * 4).div_ceil(3) > MAX_CIPHERTEXT_BYTES {
            return Err(CryptoError::Encode("plaintext is too long".to_owned()));
        }
        let key = self.keys.current();
        let mut nonce = [0; NONCE_BYTES];
        getrandom::fill(&mut nonce).map_err(|_| CryptoError::Random)?;
        let header = header(key);
        let aad = associated_data(&header, context);
        let payload = Payload {
            msg: plaintext,
            aad: &aad,
        };
        let ciphertext = key
            .cipher()
            .encrypt(&nonce.into(), payload)
            .map_err(|_| CryptoError::Encode("plaintext is too long".to_owned()))?;
        let mut sealed = Vec::with_capacity(HEADER_BYTES + NONCE_BYTES + ciphertext.len());
        sealed.extend_from_slice(&header);
        sealed.extend_from_slice(&nonce);
        sealed.extend(ciphertext);
        Ok(URL_SAFE_NO_PAD.encode(sealed))
    }

    pub(super) fn open(&self, token: &str, context: &[u8]) -> Result<Vec<u8>, CryptoError> {
        if token.len() > MAX_CIPHERTEXT_BYTES {
            return Err(CryptoError::Malformed);
        }
        let bytes = URL_SAFE_NO_PAD
            .decode(token)
            .map_err(|_| CryptoError::Malformed)?;
        if bytes.len() < SEALED_OVERHEAD || bytes[0] != VERSION {
            return Err(CryptoError::Malformed);
        }
        let (header, rest) = bytes.split_at(HEADER_BYTES);
        let (nonce, ciphertext) = rest.split_at(NONCE_BYTES);
        let nonce = <[u8; NONCE_BYTES]>::try_from(nonce).map_err(|_| CryptoError::Malformed)?;
        let aad = associated_data(header, context);
        // 4 字节编号可能撞车，编号相同的密钥逐把尝试。
        self.keys
            .all()
            .iter()
            .filter(|key| key.id()[..] == header[1..])
            .find_map(|key| {
                key.cipher()
                    .decrypt(
                        &nonce.into(),
                        Payload {
                            msg: ciphertext,
                            aad: &aad,
                        },
                    )
                    .ok()
            })
            .ok_or(CryptoError::Invalid)
    }
}

fn header(key: &AppKey) -> [u8; HEADER_BYTES] {
    let mut header = [VERSION; HEADER_BYTES];
    header[1..].copy_from_slice(&key.id());
    header
}

/// 前缀与 private cookie 的上下文前缀不同，用途串与 cookie 名写成同一个词也不会互通。
fn purpose_context(purpose: &str) -> Vec<u8> {
    [PURPOSE_CONTEXT, purpose.as_bytes()].concat()
}

fn associated_data(header: &[u8], context: &[u8]) -> Vec<u8> {
    let mut aad = Vec::with_capacity(header.len() + context.len());
    aad.extend_from_slice(header);
    aad.extend_from_slice(context);
    aad
}
