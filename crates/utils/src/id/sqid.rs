use super::obfuscate::{IdObfuscator, default_snowflake_obfuscator};
use super::radix::MAX_ENCODED_ID_LEN;
use super::{IdError, SnowflakeId};
use std::collections::HashSet;
use std::sync::OnceLock;

/// 构建 [`SqidCodec`] 的可链式配置项，默认启用 [`IdObfuscator`] 保护 [`SnowflakeId`] 时间序。
#[derive(Clone, Debug)]
pub struct SqidOptions {
    alphabet: String,
    min_length: u8,
    blocklist: Option<HashSet<String>>,
    obfuscator: Option<IdObfuscator>,
}

impl Default for SqidOptions {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! preset_options {
    ($($(#[$meta:meta])* $name:ident => $alpha:literal;)*) => {$(
        $(#[$meta])*
        pub fn $name() -> Self { Self::new().with_alphabet($alpha) }
    )*};
}

impl SqidOptions {
    /// 使用默认 62 字符字母表、`min_length = 0`、默认敏感词表与 63-bit 混淆器构造配置。
    pub fn new() -> Self {
        Self {
            alphabet: sqids::DEFAULT_ALPHABET.into(),
            min_length: 0,
            blocklist: None,
            obfuscator: Some(default_snowflake_obfuscator().clone()),
        }
    }

    preset_options! {
        /// 构造小写 Base36 字母表的 Sqids 配置，便于不区分大小写场景输入。
        base36 => "0123456789abcdefghijklmnopqrstuvwxyz";
        /// 构造去除易混字符的小写 31 字符字母表配置，适合人工抄录与口头核对。
        no_lookalike => "23456789abcdefghjkmnpqrstuvwxyz";
        /// 构造小写 Crockford Base32 字母表的 Sqids 配置。
        crockford32 => "0123456789abcdefghjkmnpqrstvwxyz";
    }

    /// 替换编码使用的字母表；有效性在 [`Self::build`] 时统一校验。
    pub fn with_alphabet(mut self, alphabet: impl Into<String>) -> Self {
        self.alphabet = alphabet.into();
        self
    }

    /// 使用密钥以 SplitMix64 + Fisher-Yates 确定性洗牌字母表，隔离不同业务域码表。
    pub fn with_keyed_alphabet(mut self, alphabet: &str, key: &[u8]) -> Self {
        let mut chars: Vec<char> = alphabet.chars().collect();
        let mut state = derive_key_state(key);
        for idx in (1..chars.len()).rev() {
            chars.swap(idx, (splitmix64(&mut state) as usize) % (idx + 1));
        }
        self.alphabet = chars.into_iter().collect();
        self
    }

    /// 设置编码输出的最短字符长度，不足时由 Sqids 自动补齐填充位。
    pub fn with_min_length(mut self, min_length: u8) -> Self {
        self.min_length = min_length;
        self
    }

    /// 完全替换敏感词黑名单；编码时会跳过命中禁用词的候选串。
    pub fn with_blocklist<I, S>(mut self, words: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.blocklist = Some(words.into_iter().map(Into::into).collect());
        self
    }

    /// 在默认（或当前）敏感词黑名单基础上追加自定义禁用词。
    pub fn with_extra_blocklist<I, S>(mut self, words: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.blocklist
            .get_or_insert_with(sqids::default_blocklist)
            .extend(words.into_iter().map(Into::into));
        self
    }

    /// 指定用于 [`SnowflakeId`] 编码前打散时序前缀的 [`IdObfuscator`]。
    pub fn with_obfuscator(mut self, obfuscator: IdObfuscator) -> Self {
        self.obfuscator = Some(obfuscator);
        self
    }

    /// 关闭 [`SnowflakeId`] 前置混淆，直接对原始 64 位数值执行 Sqids 编码。
    pub fn without_obfuscator(mut self) -> Self {
        self.obfuscator = None;
        self
    }

    /// 校验字母表并构造 [`SqidCodec`]；纯小写/数字字母表自动开启解码小写归一化。
    pub fn build(self) -> Result<SqidCodec, IdError> {
        validate_sqid_alphabet(&self.alphabet)?;
        let a = self.alphabet.as_bytes();
        let lowercase_normalize = !a.iter().any(u8::is_ascii_uppercase)
            && a.iter()
                .any(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        let o = sqids::Options::new(Some(self.alphabet), Some(self.min_length), self.blocklist);
        let inner =
            sqids::Sqids::new(Some(o)).map_err(|e| IdError::InvalidAlphabet(e.to_string()))?;
        Ok(SqidCodec {
            inner,
            obfuscator: self.obfuscator,
            lowercase_normalize,
        })
    }
}

/// 基于 Sqids 的无符号整数与 [`SnowflakeId`] 短串编解码器。
#[derive(Clone, Debug)]
pub struct SqidCodec {
    inner: sqids::Sqids,
    obfuscator: Option<IdObfuscator>,
    lowercase_normalize: bool,
}

impl Default for SqidCodec {
    fn default() -> Self {
        Self::new()
    }
}

macro_rules! preset_codecs {
    ($($(#[$meta:meta])* $name:ident;)*) => {$(
        $(#[$meta])*
        pub fn $name() -> Self { SqidOptions::$name().build().expect("valid") }
    )*};
}

impl SqidCodec {
    preset_codecs! {
        /// 构造默认 62 字符 Sqids 编解码器。
        new;
        /// 构造小写 Base36 Sqids 编解码器。
        base36;
        /// 构造无易混字符 Sqids 编解码器。
        no_lookalike;
        /// 构造小写 Crockford Base32 Sqids 编解码器。
        crockford32;
    }

    /// 从自定义 [`SqidOptions`] 构建编解码器。
    pub fn from_options(options: SqidOptions) -> Result<Self, IdError> {
        options.build()
    }

    /// 将多组 `u64` 编码为单个 Sqids 字符串；空切片拒绝编码以防产生空串。
    pub fn encode_many(&self, numbers: &[u64]) -> Result<String, IdError> {
        if numbers.is_empty() {
            return Err(IdError::SqidFailed("empty slice".into()));
        }
        let encoded = self.inner.encode(numbers);
        encoded.map_err(|e| IdError::SqidFailed(e.to_string()))
    }

    /// 解码 Sqids 字符串并通过重编码校验规范性，拒绝空串、超长或非规范输入。
    pub fn decode_many(&self, input: &str) -> Result<Vec<u64>, IdError> {
        if input.is_empty() || input.len() > MAX_ENCODED_ID_LEN {
            return Err(IdError::InvalidEncoding("invalid sqid length".into()));
        }
        let lowered = self.lowercase_normalize.then(|| input.to_ascii_lowercase());
        let target = lowered.as_deref().unwrap_or(input);
        let decoded = self.inner.decode(target);
        if self.inner.encode(&decoded).ok().as_deref() != Some(target) {
            return Err(IdError::InvalidEncoding("non-canonical sqid".into()));
        }
        Ok(decoded)
    }

    /// 将单个 `u64` 编码为 Sqids 字符串。
    pub fn encode_u64(&self, value: u64) -> Result<String, IdError> {
        self.encode_many(&[value])
    }

    /// 解码仅包含单个 `u64` 的 Sqids 字符串；多值输入视为格式错误。
    pub fn decode_u64(&self, input: &str) -> Result<u64, IdError> {
        let decoded = self.decode_many(input)?;
        if decoded.len() != 1 {
            return Err(IdError::InvalidEncoding("expected single sqid".into()));
        }
        Ok(decoded[0])
    }

    /// 编码 [`SnowflakeId`]；若配置了混淆器则先混淆再编码，避免相邻 ID 暴露共同前缀。
    pub fn encode_snowflake(&self, id: SnowflakeId) -> Result<String, IdError> {
        let val = match &self.obfuscator {
            Some(o) => o.obfuscate_snowflake(id)?,
            None => id.as_u64(),
        };
        self.encode_u64(val)
    }

    /// 解码为 [`SnowflakeId`]，并在未启用混淆时校验数值不超过 `i64::MAX`。
    pub fn decode_snowflake(&self, input: &str) -> Result<SnowflakeId, IdError> {
        let val = self.decode_u64(input)?;
        if let Some(obfuscator) = &self.obfuscator {
            return obfuscator.deobfuscate_snowflake(val);
        }
        let raw = i64::try_from(val).map_err(|_| IdError::InvalidSnowflakeId("overflow".into()))?;
        SnowflakeId::from_i64(raw)
    }
}

pub(crate) fn default_sqid_codec() -> &'static SqidCodec {
    static DEFAULT: OnceLock<SqidCodec> = OnceLock::new();
    DEFAULT.get_or_init(SqidCodec::new)
}

fn validate_sqid_alphabet(alphabet: &str) -> Result<(), IdError> {
    if !alphabet.is_ascii() || alphabet.len() < 3 {
        return Err(IdError::InvalidAlphabet("need >= 3 ASCII".into()));
    }
    let mut seen = [false; 128];
    for byte in alphabet.bytes() {
        if std::mem::replace(&mut seen[byte as usize], true) {
            return Err(IdError::InvalidAlphabet(format!("dup '{}'", byte as char)));
        }
    }
    Ok(())
}

fn derive_key_state(key: &[u8]) -> u64 {
    let mut state = 0x6A09_E667_F3BC_C909_u64 ^ (key.len() as u64);
    for &byte in key {
        state = splitmix64(&mut (state ^ u64::from(byte)));
    }
    splitmix64(&mut state)
}

fn splitmix64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let z = (*state ^ (*state >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    let z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}
