use super::obfuscate::{IdObfuscator, default_snowflake_obfuscator};
use super::{IdError, SnowflakeId};
use std::sync::OnceLock;

/// 进制编码字符串的最大合法字节长度，防止畸形长输入消耗解码预算。
pub(crate) const MAX_ENCODED_ID_LEN: usize = 128;

const INVALID_DIGIT: u8 = u8::MAX;
const BASE36_STR: &str = "0123456789abcdefghijklmnopqrstuvwxyz";
const BASE62_STR: &str = "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
const CROCKFORD32_STR: &str = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";
const BASE58_STR: &str = "123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz";
const NO_LOOKALIKE_STR: &str = "23456789abcdefghjkmnpqrstuvwxyz";
const NO_LOOKALIKE_MIXED_STR: &str = "23456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghjkmnpqrstuvwxyz";

/// 进制编码与短码生成共用的字符表定义。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum IdAlphabet {
    /// 小写 Base36（解码大小写不敏感）。
    Base36,
    /// 标准 Base62（大小写敏感）。
    Base62,
    /// Crockford Base32（忽略 `-` 分隔符并将 `I/L` 归为 `1`、`O` 归为 `0`）。
    CrockfordBase32,
    /// Bitcoin Base58（剔除易混字符，大小写敏感）。
    Base58,
    /// 31 字符小写无歧义字符表（解码大小写不敏感）。
    NoLookalike,
    /// 55 字符大小写混合无歧义字符表（大小写敏感）。
    NoLookalikeMixed,
    /// 自定义 ASCII 字符表（2..=128 个互异可见非空白字符，大小写敏感）。
    Custom(String),
}

impl IdAlphabet {
    /// 返回底层字符表字符串切片。
    pub fn as_str(&self) -> &str {
        match self {
            Self::Base36 => BASE36_STR,
            Self::Base62 => BASE62_STR,
            Self::CrockfordBase32 => CROCKFORD32_STR,
            Self::Base58 => BASE58_STR,
            Self::NoLookalike => NO_LOOKALIKE_STR,
            Self::NoLookalikeMixed => NO_LOOKALIKE_MIXED_STR,
            Self::Custom(alphabet) => alphabet.as_str(),
        }
    }

    /// 校验字符表是否满足长度、可见 ASCII 与互异性约束。
    pub fn validate(&self) -> Result<(), IdError> {
        let Self::Custom(alphabet) = self else {
            return Ok(());
        };
        let bytes = alphabet.as_bytes();
        if !(2..=MAX_ENCODED_ID_LEN).contains(&bytes.len()) {
            return Err(IdError::InvalidAlphabet(format!(
                "custom alphabet length must be 2..={MAX_ENCODED_ID_LEN}, got {}",
                bytes.len()
            )));
        }
        let mut seen = [false; 128];
        for &byte in bytes {
            if !byte.is_ascii_graphic() {
                return Err(IdError::InvalidAlphabet(format!(
                    "non-graphic byte 0x{byte:02x}"
                )));
            }
            if seen[usize::from(byte)] {
                return Err(IdError::InvalidAlphabet(format!(
                    "duplicate char {:?}",
                    char::from(byte)
                )));
            }
            seen[usize::from(byte)] = true;
        }
        Ok(())
    }
}

/// 面向 `u64` 与 [`SnowflakeId`] 的定进制字符串编解码器，可选前置 Feistel 混淆。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RadixCodec {
    alphabet: IdAlphabet,
    min_length: usize,
    obfuscator: Option<IdObfuscator>,
    decode_table: [u8; 128],
}

impl RadixCodec {
    /// 基于给定字符表构造编解码器。
    pub fn new(alphabet: IdAlphabet) -> Result<Self, IdError> {
        alphabet.validate()?;
        Ok(Self::from_validated(alphabet))
    }

    /// 构造 Base36 编解码器。
    pub fn base36() -> Self {
        Self::from_validated(IdAlphabet::Base36)
    }
    /// 构造 Base62 编解码器。
    pub fn base62() -> Self {
        Self::from_validated(IdAlphabet::Base62)
    }
    /// 构造 Crockford Base32 编解码器。
    pub fn crockford32() -> Self {
        Self::from_validated(IdAlphabet::CrockfordBase32)
    }
    /// 构造 Base58 编解码器。
    pub fn base58() -> Self {
        Self::from_validated(IdAlphabet::Base58)
    }
    /// 构造 31 字符无歧义小写编解码器。
    pub fn no_lookalike() -> Self {
        Self::from_validated(IdAlphabet::NoLookalike)
    }
    /// 构造 55 字符无歧义大小写混合编解码器。
    pub fn no_lookalike_mixed() -> Self {
        Self::from_validated(IdAlphabet::NoLookalikeMixed)
    }

    /// 设置编码输出最小长度，不足时左侧补零位字符。
    pub fn with_min_length(mut self, min_length: usize) -> Result<Self, IdError> {
        if min_length > MAX_ENCODED_ID_LEN {
            return Err(IdError::InvalidLength {
                length: min_length,
                min: 0,
                max: MAX_ENCODED_ID_LEN,
            });
        }
        self.min_length = min_length;
        Ok(self)
    }

    /// 绑定整数混淆器，使输出在编码前先经 Feistel 排列打乱连续性。
    pub fn with_obfuscator(mut self, obfuscator: IdObfuscator) -> Self {
        self.obfuscator = Some(obfuscator);
        self
    }

    /// 移除已绑定的整数混淆器，退回明文进制编码。
    pub fn without_obfuscator(mut self) -> Self {
        self.obfuscator = None;
        self
    }

    /// 将无符号 64 位整数编码为字符串；若配置了混淆器则先执行范围校验与混淆。
    pub fn encode_u64(&self, value: u64) -> Result<String, IdError> {
        let raw = match &self.obfuscator {
            Some(obfuscator) => obfuscator.obfuscate_u64(value)?,
            None => value,
        };
        Ok(self.encode_raw_u64(raw))
    }

    /// 将编码字符串还原为无符号 64 位整数；若配置了混淆器则执行逆向还原。
    pub fn decode_u64(&self, input: &str) -> Result<u64, IdError> {
        let raw = self.decode_raw_u64(input)?;
        match &self.obfuscator {
            Some(obfuscator) => obfuscator.deobfuscate_u64(raw),
            None => Ok(raw),
        }
    }

    /// 将 63 位 [`SnowflakeId`] 编码为字符串；启用混淆器时要求位宽至少为 63。
    pub fn encode_snowflake(&self, id: SnowflakeId) -> Result<String, IdError> {
        let raw = match &self.obfuscator {
            Some(obfuscator) => obfuscator.obfuscate_snowflake(id)?,
            None => id.as_u64(),
        };
        Ok(self.encode_raw_u64(raw))
    }

    /// 将编码字符串解码并校验为 [`SnowflakeId`]。
    pub fn decode_snowflake(&self, input: &str) -> Result<SnowflakeId, IdError> {
        let raw = self.decode_raw_u64(input)?;
        if let Some(obfuscator) = &self.obfuscator {
            return obfuscator.deobfuscate_snowflake(raw);
        }
        let signed = i64::try_from(raw).map_err(|_| {
            IdError::InvalidSnowflakeId(format!("value {raw} exceeds snowflake range"))
        })?;
        SnowflakeId::from_i64(signed)
    }

    fn from_validated(alphabet: IdAlphabet) -> Self {
        let decode_table = build_decode_table(&alphabet);
        Self {
            alphabet,
            min_length: 0,
            obfuscator: None,
            decode_table,
        }
    }

    fn encode_raw_u64(&self, mut value: u64) -> String {
        let digits = self.alphabet.as_str().as_bytes();
        let radix = digits.len() as u64;
        let mut encoded = Vec::with_capacity(self.min_length.max(16));
        loop {
            encoded.push(digits[(value % radix) as usize]);
            value /= radix;
            if value == 0 {
                break;
            }
        }
        while encoded.len() < self.min_length {
            encoded.push(digits[0]);
        }
        encoded.reverse();
        String::from_utf8(encoded).expect("validated alphabet is pure ASCII")
    }

    fn decode_raw_u64(&self, input: &str) -> Result<u64, IdError> {
        if input.is_empty() {
            return Err(IdError::InvalidEncoding(
                "encoded id must not be empty".to_owned(),
            ));
        }
        if input.len() > MAX_ENCODED_ID_LEN {
            return Err(IdError::InvalidLength {
                length: input.len(),
                min: 1,
                max: MAX_ENCODED_ID_LEN,
            });
        }
        let radix = self.alphabet.as_str().len() as u64;
        let (mut acc, mut digit_count) = (0_u64, 0_usize);
        for byte in input.bytes() {
            if self.alphabet == IdAlphabet::CrockfordBase32 && byte == b'-' {
                continue;
            }
            if byte >= 128 || self.decode_table[usize::from(byte)] == INVALID_DIGIT {
                return Err(IdError::InvalidEncoding(format!(
                    "invalid character in id: {input:?}"
                )));
            }
            let digit = u64::from(self.decode_table[usize::from(byte)]);
            acc = acc
                .checked_mul(radix)
                .and_then(|value| value.checked_add(digit))
                .ok_or_else(|| {
                    IdError::InvalidEncoding(format!("encoded id overflows u64: {input:?}"))
                })?;
            digit_count += 1;
        }
        if digit_count == 0 {
            return Err(IdError::InvalidEncoding(
                "encoded id contains no digits".to_owned(),
            ));
        }
        Ok(acc)
    }
}

fn build_decode_table(alphabet: &IdAlphabet) -> [u8; 128] {
    let mut table = [INVALID_DIGIT; 128];
    let case_insensitive = matches!(
        alphabet,
        IdAlphabet::Base36 | IdAlphabet::CrockfordBase32 | IdAlphabet::NoLookalike
    );
    for (index, &byte) in alphabet.as_str().as_bytes().iter().enumerate() {
        let value = index as u8;
        if case_insensitive {
            table[usize::from(byte.to_ascii_lowercase())] = value;
            table[usize::from(byte.to_ascii_uppercase())] = value;
        } else {
            table[usize::from(byte)] = value;
        }
    }
    if matches!(alphabet, IdAlphabet::CrockfordBase32) {
        // 兼容 Crockford 规范中的易混字符别名，降低人工录入错误。
        for alias in *b"IiLl" {
            table[usize::from(alias)] = 1;
        }
        for alias in *b"Oo" {
            table[usize::from(alias)] = 0;
        }
    }
    table
}

macro_rules! define_codec_singleton {
    ($fn_name:ident, $cell:ident, $init:expr) => {
        static $cell: OnceLock<RadixCodec> = OnceLock::new();
        pub(crate) fn $fn_name() -> &'static RadixCodec {
            $cell.get_or_init(|| $init)
        }
    };
}

define_codec_singleton!(plain_base36_codec, PLAIN_BASE36, RadixCodec::base36());
define_codec_singleton!(plain_base62_codec, PLAIN_BASE62, RadixCodec::base62());
define_codec_singleton!(
    plain_crockford32_codec,
    PLAIN_CROCKFORD32,
    RadixCodec::crockford32()
);
define_codec_singleton!(plain_base58_codec, PLAIN_BASE58, RadixCodec::base58());
define_codec_singleton!(
    obfuscated_base36_codec,
    OBF_BASE36,
    RadixCodec::base36().with_obfuscator(default_snowflake_obfuscator().clone())
);
define_codec_singleton!(
    obfuscated_base62_codec,
    OBF_BASE62,
    RadixCodec::base62().with_obfuscator(default_snowflake_obfuscator().clone())
);
define_codec_singleton!(
    obfuscated_crockford32_codec,
    OBF_CROCKFORD32,
    RadixCodec::crockford32().with_obfuscator(default_snowflake_obfuscator().clone())
);
define_codec_singleton!(
    obfuscated_base58_codec,
    OBF_BASE58,
    RadixCodec::base58().with_obfuscator(default_snowflake_obfuscator().clone())
);
