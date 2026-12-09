use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_utils::crypto::fill_random_bytes;
use secrecy::zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};
use std::fmt;
use std::sync::Arc;

/// `app.key` 解码后的最少字节数，与 `openssl rand 64 | base64` 的输出一致。
pub const MIN_APP_KEY_BYTES: usize = 64;
pub(super) const KEY_ID_BYTES: usize = 4;
const MAX_APP_KEY_BASE64_BYTES: usize = 4_096;

/// 一把应用密钥派生出的加密子密钥、签名子密钥、密钥编号与供其他组件再派生的根；主密钥本身不保留。
/// 加密与签名用不同子密钥，泄露一种用途的输出不帮助伪造另一种；离开作用域时清零内存中的密钥字节。
#[derive(Clone)]
pub struct AppKey {
    id: [u8; KEY_ID_BYTES],
    encryption: Zeroizing<[u8; kxed_utils::crypto::AES256_KEY_BYTES]>,
    mac: Zeroizing<[u8; blake3::KEY_LEN]>,
    derivation: Zeroizing<[u8; blake3::KEY_LEN]>,
}

impl Drop for AppKey {
    fn drop(&mut self) {
        self.id.zeroize();
        self.encryption.zeroize();
        self.mac.zeroize();
        self.derivation.zeroize();
    }
}

impl ZeroizeOnDrop for AppKey {}

#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AppKeyError;

impl fmt::Display for AppKeyError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "app key must be standard base64 of at least {MIN_APP_KEY_BYTES} bytes (high-entropy, not all-identical or placeholder); generate one with `<app> setup --keygen` or `openssl rand 64 | base64 | tr -d '\\n'`"
        )
    }
}

impl std::error::Error for AppKeyError {}

impl AppKey {
    /// `bytes` 是随机生成的主密钥，至少 64 字节。
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, AppKeyError> {
        if bytes.len() < MIN_APP_KEY_BYTES {
            return Err(AppKeyError);
        }
        let encryption = Zeroizing::new(blake3::derive_key("kxed app.key 2026 encryption", bytes));
        let mac = Zeroizing::new(blake3::derive_key("kxed app.key 2026 signing", bytes));
        let fingerprint = Zeroizing::new(blake3::derive_key("kxed app.key 2026 key id", bytes));
        let derivation = Zeroizing::new(blake3::derive_key("kxed app.key 2026 subkeys", bytes));
        let mut id = [0; KEY_ID_BYTES];
        id.copy_from_slice(&fingerprint[..KEY_ID_BYTES]);
        Ok(Self {
            id,
            encryption,
            mac,
            derivation,
        })
    }

    /// 按 `purpose` 派生子密钥填满 `out`：同一主密钥与用途总得到同一结果，用途不同的输出互不相关。
    /// session cookie、Fly TOTP 等组件据此只配 `app.key` 一把，轮换随 `app.previous_keys` 一起走。
    pub fn derive(&self, purpose: &str, out: &mut [u8]) {
        let mut hasher = blake3::Hasher::new_keyed(&self.derivation);
        hasher.update(&(purpose.len() as u64).to_le_bytes());
        hasher.update(purpose.as_bytes());
        hasher.finalize_xof().fill(out);
    }

    /// 生成 64 字节真随机主密钥并编码为标准 base64，可直接写入 `KXED__APP__KEY`。
    pub fn generate_base64() -> Result<String, AppKeyError> {
        let mut bytes = Zeroizing::new([0u8; MIN_APP_KEY_BYTES]);
        fill_random_bytes(bytes.as_mut()).map_err(|_| AppKeyError)?;
        Ok(STANDARD.encode(bytes.as_ref()))
    }

    /// 配置里的写法：标准 base64，可带 `base64:` 前缀，空白（`openssl rand -base64` 的折行）忽略；错误不回显输入。
    pub fn from_base64(text: &str) -> Result<Self, AppKeyError> {
        let (bytes, weak) = decode_base64_key(text)?;
        if weak {
            return Err(AppKeyError);
        }
        Self::from_bytes(&bytes)
    }

    /// 供 `app.previous_keys` 轮换兼容旧版密钥使用：仅校验长度与标准 base64 编码，不拦截弱密钥或占位词，
    /// 让旧版本（如 `v0.0.10-alpha`）生成的密文可零停机过渡到新主密钥。返回值第二项表示该密钥是否属于弱密钥。
    pub(super) fn from_base64_previous(text: &str) -> Result<(Self, bool), AppKeyError> {
        let (bytes, weak) = decode_base64_key(text)?;
        Ok((Self::from_bytes(&bytes)?, weak))
    }

    pub(super) fn id(&self) -> [u8; KEY_ID_BYTES] {
        self.id
    }

    pub(super) fn encryption_key(&self) -> &[u8; kxed_utils::crypto::AES256_KEY_BYTES] {
        &self.encryption
    }

    pub(super) fn mac(&self) -> &[u8; blake3::KEY_LEN] {
        &self.mac
    }
}

impl fmt::Debug for AppKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("AppKey([redacted])")
    }
}

/// 应用密钥环：当前主密钥（`app.key`）在前，`app.previous_keys` 按配置顺序在后；
/// 只用第一把签发/加密，全部用来验证/解密以支持无停机密钥轮换。
#[derive(Clone, Debug)]
pub struct AppKeyRing(Arc<[AppKey]>);

impl AppKeyRing {
    /// 以当前主密钥与轮换前旧密钥列表构造密钥环。
    pub fn new(current: AppKey, previous: impl IntoIterator<Item = AppKey>) -> Self {
        Self(std::iter::once(current).chain(previous).collect())
    }

    /// 当前生效的主密钥（对应 `app.key`）。
    pub fn current(&self) -> &AppKey {
        &self.0[0]
    }

    /// 轮换保留的旧密钥切片（对应 `app.previous_keys`，按配置顺序排列）。
    pub fn previous(&self) -> &[AppKey] {
        &self.0[1..]
    }

    /// 全部密钥切片：当前主密钥在前，轮换旧密钥在后。
    pub fn all(&self) -> &[AppKey] {
        &self.0
    }

    /// 密钥环中密钥总数（至少为 1）。
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// 是否为空（经 [`Self::new`] 构造的密钥环始终非空）。
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 追加一把只用于解密/验签的轮换前旧密钥并返回新的密钥环。
    #[must_use]
    pub fn with_previous(&self, previous: AppKey) -> Self {
        Self(
            self.0
                .iter()
                .cloned()
                .chain(std::iter::once(previous))
                .collect(),
        )
    }
}

/// 字段按长度前缀写入，`("ab", "c")` 与 `("a", "bc")` 得到不同的 MAC。
pub(super) struct MacInput(blake3::Hasher);

impl MacInput {
    pub(super) fn new(key: &AppKey, domain: &str) -> Self {
        let mut input = Self(blake3::Hasher::new_keyed(key.mac()));
        input.field(domain.as_bytes());
        input
    }

    pub(super) fn field(&mut self, bytes: &[u8]) -> &mut Self {
        self.0.update(&(bytes.len() as u64).to_le_bytes());
        self.0.update(bytes);
        self
    }

    pub(super) fn finish(&self) -> blake3::Hash {
        self.0.finalize()
    }
}

/// `blake3::Hash` 与字节切片的比较是常量时间的；长度不符直接不等。
pub(super) fn mac_matches(expected: &blake3::Hash, provided: &[u8]) -> bool {
    provided.len() == blake3::OUT_LEN && PartialEq::<[u8]>::eq(expected, provided)
}

fn decode_base64_key(text: &str) -> Result<(Zeroizing<Vec<u8>>, bool), AppKeyError> {
    if text.len() > MAX_APP_KEY_BASE64_BYTES {
        return Err(AppKeyError);
    }
    let text = text.trim();
    let text = text.strip_prefix("base64:").unwrap_or(text);
    let compact: Zeroizing<String> = Zeroizing::new(text.split_ascii_whitespace().collect());
    let placeholder = has_placeholder_pattern(&compact);
    let bytes = Zeroizing::new(STANDARD.decode(compact.as_str()).map_err(|_| AppKeyError)?);
    let weak = placeholder || is_weak_key_bytes(&bytes);
    Ok((bytes, weak))
}

/// 拦截全同字节、1..=4 字节短周期重复、单调递增字节或明显占位词，防止示例密钥漏进生产。
pub fn is_weak_key_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() {
        return true;
    }
    if (1..=4).any(|period| {
        bytes.len() > period
            && bytes
                .iter()
                .enumerate()
                .all(|(index, &byte)| byte == bytes[index % period])
    }) {
        return true;
    }
    if bytes.len() >= 8
        && bytes
            .windows(2)
            .all(|pair| pair[1] == pair[0].wrapping_add(1))
    {
        return true;
    }
    std::str::from_utf8(bytes).is_ok_and(has_placeholder_pattern)
}

fn has_placeholder_pattern(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    const PLACEHOLDERS: &[&str] = &[
        "changeme",
        "change-me",
        "change_me",
        "placeholder",
        "replace-me",
        "replace_me",
        "your-secret",
        "your_secret",
        "example-key",
        "example_key",
        "dummy-key",
        "dummy_key",
        "insecure",
    ];
    PLACEHOLDERS.iter().any(|needle| lower.contains(needle))
}
