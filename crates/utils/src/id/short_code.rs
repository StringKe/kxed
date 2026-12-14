use super::radix::IdAlphabet;
use super::IdError;

/// 短码允许的默认最小长度。
pub const MIN_SHORT_CODE_LEN: usize = 6;
/// 未指定长度时采用的默认短码长度。
pub const DEFAULT_SHORT_CODE_LEN: usize = 8;
/// 短码允许的最大长度，控制单次生成缓冲区上限。
pub const MAX_SHORT_CODE_LEN: usize = 32;

const MAX_REJECTION_ATTEMPTS: usize = 64;

/// 短码生成配置项，通过 [`ShortCodeOptions::build`] 校验后产出 [`ShortCodeGenerator`]。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortCodeOptions {
    length: usize,
    alphabet: IdAlphabet,
    min_length: usize,
    max_length: usize,
    require_letter_and_digit: bool,
    leading_letter: bool,
    prefix: Option<String>,
    excluded_chars: String,
}

impl Default for ShortCodeOptions {
    fn default() -> Self {
        Self {
            length: DEFAULT_SHORT_CODE_LEN, alphabet: IdAlphabet::NoLookalike,
            min_length: MIN_SHORT_CODE_LEN, max_length: MAX_SHORT_CODE_LEN,
            require_letter_and_digit: true, leading_letter: false,
            prefix: None, excluded_chars: String::new(),
        }
    }
}

impl ShortCodeOptions {
    /// 按默认无歧义小写字符表构造指定长度的短码配置。
    pub fn new(length: usize) -> Self { Self { length, ..Self::default() } }
    /// 使用 31 字符小写无歧义字符表构造短码配置。
    pub fn no_lookalike(length: usize) -> Self { Self::new(length).with_alphabet(IdAlphabet::NoLookalike) }
    /// 使用 55 字符大小写混合无歧义字符表构造短码配置。
    pub fn no_lookalike_mixed(length: usize) -> Self { Self::new(length).with_alphabet(IdAlphabet::NoLookalikeMixed) }
    /// 使用 Base36 字符表构造短码配置。
    pub fn base36(length: usize) -> Self { Self::new(length).with_alphabet(IdAlphabet::Base36) }
    /// 使用 Base62 字符表构造短码配置。
    pub fn base62(length: usize) -> Self { Self::new(length).with_alphabet(IdAlphabet::Base62) }
    /// 使用 Crockford Base32 字符表构造短码配置。
    pub fn crockford32(length: usize) -> Self { Self::new(length).with_alphabet(IdAlphabet::CrockfordBase32) }
    /// 设置默认生成的短码字符长度。
    pub fn with_length(mut self, length: usize) -> Self { self.length = length; self }
    /// 设置校验与生成允许的最小长度。
    pub fn with_min_length(mut self, min_length: usize) -> Self { self.min_length = min_length; self }
    /// 设置校验与生成允许的最大长度。
    pub fn with_max_length(mut self, max_length: usize) -> Self { self.max_length = max_length; self }
    /// 替换生成使用的基础字符表。
    pub fn with_alphabet(mut self, alphabet: IdAlphabet) -> Self { self.alphabet = alphabet; self }
    /// 从有效字符表中剔除指定字符。
    pub fn with_excluded_chars(mut self, chars: impl Into<String>) -> Self { self.excluded_chars = chars.into(); self }
    /// 设置业务前缀，生成结果将以 `<prefix>_<code>` 形式输出。
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self { self.prefix = Some(prefix.into()); self }
    /// 要求短码同时包含至少一个 ASCII 字母与一个 ASCII 数字。
    pub fn with_require_letter_and_digit(mut self) -> Self { self.require_letter_and_digit = true; self }
    /// 关闭同时包含字母与数字的约束，允许纯数字或纯字母结果。
    pub fn without_require_letter_and_digit(mut self) -> Self { self.require_letter_and_digit = false; self }
    /// 要求短码首字符必须为 ASCII 字母。
    pub fn with_leading_letter(mut self) -> Self { self.leading_letter = true; self }
    /// 允许短码首字符为数字或字母。
    pub fn without_leading_letter(mut self) -> Self { self.leading_letter = false; self }
    /// 校验配置并构造不可变的 [`ShortCodeGenerator`]。
    pub fn build(self) -> Result<ShortCodeGenerator, IdError> { ShortCodeGenerator::new(self) }
    /// 按当前配置直接校验并生成一条随机短码。
    pub fn generate(&self) -> Result<String, IdError> { ShortCodeGenerator::new(self.clone())?.generate() }
}

/// 经过完整约束校验的无偏随机短码生成器与格式校验器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortCodeGenerator {
    effective_alphabet: String,
    letters: Vec<u8>,
    digits: Vec<u8>,
    allowed: [bool; 128],
    length: usize,
    min_length: usize,
    max_length: usize,
    require_letter_and_digit: bool,
    leading_letter: bool,
    prefix: Option<String>,
}

impl Default for ShortCodeGenerator {
    fn default() -> Self {
        Self::new(ShortCodeOptions::default()).expect("default short code options are valid")
    }
}

impl ShortCodeGenerator {
    /// 校验配置并构建短码生成器。
    pub fn new(options: ShortCodeOptions) -> Result<Self, IdError> {
        validate_lengths(&options)?;
        options.alphabet.validate()?;
        let (effective_bytes, letters, digits, allowed) = build_effective_alphabet(&options);
        if !(2..=255).contains(&effective_bytes.len()) {
            return Err(IdError::InvalidAlphabet(format!(
                "effective alphabet must have 2..=255 unique ASCII chars, got {}",
                effective_bytes.len()
            )));
        }
        if options.require_letter_and_digit && options.min_length < 2 {
            return Err(IdError::InvalidLength { length: options.min_length, min: 2, max: options.max_length });
        }
        if options.require_letter_and_digit && (letters.is_empty() || digits.is_empty()) {
            return Err(IdError::InvalidAlphabet("require_letter_and_digit needs >=1 letter and >=1 digit".to_owned()));
        }
        if options.leading_letter && letters.is_empty() {
            return Err(IdError::InvalidAlphabet("leading_letter needs >=1 ASCII letter".to_owned()));
        }
        if let Some(ref prefix) = options.prefix {
            super::validate_prefix(prefix)?;
        }
        Ok(Self {
            effective_alphabet: String::from_utf8(effective_bytes).expect("validated ASCII alphabet"),
            letters, digits, allowed, length: options.length, min_length: options.min_length,
            max_length: options.max_length, require_letter_and_digit: options.require_letter_and_digit,
            leading_letter: options.leading_letter, prefix: options.prefix,
        })
    }

    /// 返回过滤排除字符后的有效字符表。
    pub fn alphabet(&self) -> &str { &self.effective_alphabet }
    /// 返回默认生成的短码长度。
    pub const fn length(&self) -> usize { self.length }
    /// 返回允许的最小短码长度。
    pub const fn min_length(&self) -> usize { self.min_length }
    /// 返回允许的最大短码长度。
    pub const fn max_length(&self) -> usize { self.max_length }
    /// 返回可选业务前缀。
    pub fn prefix(&self) -> Option<&str> { self.prefix.as_deref() }
    /// 使用默认长度生成随机短码。
    pub fn generate(&self) -> Result<String, IdError> { self.generate_with_length(self.length) }

    /// 使用指定长度生成满足全部约束的无偏随机短码。
    pub fn generate_with_length(&self, length: usize) -> Result<String, IdError> {
        if !(self.min_length..=self.max_length).contains(&length) {
            return Err(IdError::InvalidLength { length, min: self.min_length, max: self.max_length });
        }
        let mut entropy = Entropy { buf: [0_u8; 64], pos: 64 };
        let mut code = vec![0_u8; length];
        if !self.require_letter_and_digit {
            self.fill_candidate(&mut entropy, &mut code)?;
            return Ok(self.format_code(code));
        }
        for _ in 0..MAX_REJECTION_ATTEMPTS {
            self.fill_candidate(&mut entropy, &mut code)?;
            if has_letter_and_digit(&code) { return Ok(self.format_code(code)); }
        }
        // 极端偏斜字符表下保底补齐字母与数字，避免无限拒绝采样。
        if self.leading_letter {
            let digit_pos = 1 + entropy.sample_index(length - 1)?;
            code[digit_pos] = self.digits[entropy.sample_index(self.digits.len())?];
        } else {
            let letter_pos = entropy.sample_index(length)?;
            let offset = entropy.sample_index(length - 1)?;
            let digit_pos = if offset >= letter_pos { offset + 1 } else { offset };
            code[letter_pos] = self.letters[entropy.sample_index(self.letters.len())?];
            code[digit_pos] = self.digits[entropy.sample_index(self.digits.len())?];
        }
        Ok(self.format_code(code))
    }

    /// 校验输入字符串是否符合当前生成器的前缀、长度、字符集与构成约束。
    pub fn validate(&self, input: &str) -> Result<(), IdError> {
        let body = self.strip_verified_prefix(input)?;
        if !(self.min_length..=self.max_length).contains(&body.len()) {
            return Err(IdError::InvalidLength { length: body.len(), min: self.min_length, max: self.max_length });
        }
        if body.bytes().any(|byte| byte >= 128 || !self.allowed[usize::from(byte)]) {
            return Err(IdError::InvalidEncoding(format!("short code outside alphabet: {input:?}")));
        }
        if self.leading_letter && !body.as_bytes()[0].is_ascii_alphabetic() {
            return Err(IdError::InvalidEncoding("short code must start with an ASCII letter".to_owned()));
        }
        if self.require_letter_and_digit && !has_letter_and_digit(body.as_bytes()) {
            return Err(IdError::InvalidEncoding("short code must contain letter and digit".to_owned()));
        }
        Ok(())
    }

    /// 返回输入字符串是否通过 [`Self::validate`] 校验。
    pub fn is_valid(&self, input: &str) -> bool { self.validate(input).is_ok() }

    fn strip_verified_prefix<'a>(&self, input: &'a str) -> Result<&'a str, IdError> {
        let Some(expected) = &self.prefix else { return Ok(input); };
        let Some((actual, rest)) = input.split_once('_') else {
            return Err(IdError::PrefixMismatch { expected: expected.clone(), actual: String::new() });
        };
        if actual != expected {
            return Err(IdError::PrefixMismatch { expected: expected.clone(), actual: actual.to_owned() });
        }
        Ok(rest)
    }

    fn fill_candidate(&self, entropy: &mut Entropy, buf: &mut [u8]) -> Result<(), IdError> {
        let alphabet = self.effective_alphabet.as_bytes();
        for (index, slot) in buf.iter_mut().enumerate() {
            let pool = if index == 0 && self.leading_letter { &self.letters } else { alphabet };
            *slot = pool[entropy.sample_index(pool.len())?];
        }
        Ok(())
    }

    fn format_code(&self, code: Vec<u8>) -> String {
        let body = String::from_utf8(code).expect("effective alphabet is pure ASCII");
        match &self.prefix { Some(prefix) => format!("{prefix}_{body}"), None => body }
    }
}

/// 按默认配置生成指定长度的随机短码。
pub fn random_short_code(length: usize) -> Result<String, IdError> { ShortCodeOptions::new(length).generate() }

/// 按自定义配置生成一条随机短码。
pub fn random_short_code_with(options: &ShortCodeOptions) -> Result<String, IdError> { options.generate() }

fn validate_lengths(options: &ShortCodeOptions) -> Result<(), IdError> {
    if options.max_length == 0 || options.max_length > MAX_SHORT_CODE_LEN {
        return Err(IdError::InvalidLength { length: options.max_length, min: 1, max: MAX_SHORT_CODE_LEN });
    }
    if options.min_length == 0 || options.min_length > options.max_length {
        return Err(IdError::InvalidLength { length: options.min_length, min: 1, max: options.max_length });
    }
    if !(options.min_length..=options.max_length).contains(&options.length) {
        return Err(IdError::InvalidLength { length: options.length, min: options.min_length, max: options.max_length });
    }
    Ok(())
}

fn build_effective_alphabet(options: &ShortCodeOptions) -> (Vec<u8>, Vec<u8>, Vec<u8>, [bool; 128]) {
    let excluded = options.excluded_chars.as_bytes();
    let mut allowed = [false; 128];
    let mut effective = Vec::with_capacity(options.alphabet.as_str().len());
    let (mut letters, mut digits) = (Vec::new(), Vec::new());
    for &byte in options.alphabet.as_str().as_bytes() {
        if excluded.contains(&byte) || allowed[usize::from(byte)] { continue; }
        allowed[usize::from(byte)] = true;
        effective.push(byte);
        if byte.is_ascii_alphabetic() { letters.push(byte); } else if byte.is_ascii_digit() { digits.push(byte); }
    }
    (effective, letters, digits, allowed)
}

fn has_letter_and_digit(bytes: &[u8]) -> bool {
    bytes.iter().any(u8::is_ascii_alphabetic) && bytes.iter().any(u8::is_ascii_digit)
}

struct Entropy { buf: [u8; 64], pos: usize }

impl Entropy {
    fn sample_index(&mut self, bound: usize) -> Result<usize, IdError> {
        if bound <= 1 { return Ok(0); }
        // 通过拒绝采样丢弃无法整除的尾部字节区间，彻底消除模偏差。
        let max_unbiased = (256 / bound) * bound;
        loop {
            if self.pos >= self.buf.len() {
                getrandom::fill(&mut self.buf).map_err(|e| IdError::RandomUnavailable(e.to_string()))?;
                self.pos = 0;
            }
            let value = usize::from(self.buf[self.pos]);
            self.pos += 1;
            if value < max_unbiased { return Ok(value % bound); }
        }
    }
}
