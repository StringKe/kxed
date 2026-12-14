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
            length: DEFAULT_SHORT_CODE_LEN,
            alphabet: IdAlphabet::NoLookalike,
            min_length: MIN_SHORT_CODE_LEN,
            max_length: MAX_SHORT_CODE_LEN,
            require_letter_and_digit: true,
            leading_letter: false,
            prefix: None,
            excluded_chars: String::new(),
        }
    }
}

macro_rules! short_code_options_methods {
    (
        presets: [$(($p_name:ident, $p_var:ident, $p_doc:literal)),* $(,)?],
        setters: [$(($s_name:ident, $s_field:ident, $s_ty:ty, $s_doc:literal)),* $(,)?],
        toggles: [$(($on:ident, $off:ident, $t_field:ident, $doc_on:literal, $doc_off:literal)),* $(,)?]
    ) => {
        $(#[doc = $p_doc] pub fn $p_name(length: usize) -> Self { Self::new(length).with_alphabet(IdAlphabet::$p_var) })*
        $(#[doc = $s_doc] pub fn $s_name(mut self, value: $s_ty) -> Self { self.$s_field = value; self })*
        $(
            #[doc = $doc_on] pub fn $on(mut self) -> Self { self.$t_field = true; self }
            #[doc = $doc_off] pub fn $off(mut self) -> Self { self.$t_field = false; self }
        )*
    };
}

impl ShortCodeOptions {
    /// 按默认无歧义小写字符表构造指定长度的短码配置。
    pub fn new(length: usize) -> Self {
        Self {
            length,
            ..Self::default()
        }
    }

    short_code_options_methods!(
        presets: [
            (no_lookalike, NoLookalike, "使用 31 字符小写无歧义字符表构造短码配置。"),
            (no_lookalike_mixed, NoLookalikeMixed, "使用 55 字符大小写混合无歧义字符表构造短码配置。"),
            (base36, Base36, "使用 Base36 字符表构造短码配置。"),
            (base62, Base62, "使用 Base62 字符表构造短码配置。"),
            (crockford32, CrockfordBase32, "使用 Crockford Base32 字符表构造短码配置。"),
        ],
        setters: [
            (with_length, length, usize, "设置默认生成的短码字符长度。"),
            (with_min_length, min_length, usize, "设置校验与生成允许的最小长度。"),
            (with_max_length, max_length, usize, "设置校验与生成允许的最大长度。"),
            (with_alphabet, alphabet, IdAlphabet, "替换生成使用的基础字符表。"),
        ],
        toggles: [
            (with_require_letter_and_digit, without_require_letter_and_digit, require_letter_and_digit, "要求短码同时包含至少一个 ASCII 字母与一个 ASCII 数字。", "关闭同时包含字母与数字的约束，允许纯数字或纯字母结果。"),
            (with_leading_letter, without_leading_letter, leading_letter, "要求短码首字符必须为 ASCII 字母。", "允许短码首字符为数字或字母。"),
        ]
    );

    /// 从有效字符表中剔除指定字符。
    pub fn with_excluded_chars(mut self, chars: impl Into<String>) -> Self {
        self.excluded_chars = chars.into();
        self
    }

    /// 设置业务前缀，生成结果将以 `<prefix>_<code>` 形式输出。
    pub fn with_prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// 校验配置并构造不可变的 [`ShortCodeGenerator`]。
    pub fn build(self) -> Result<ShortCodeGenerator, IdError> {
        ShortCodeGenerator::new(self)
    }

    /// 按当前配置直接校验并生成一条随机短码。
    pub fn generate(&self) -> Result<String, IdError> {
        ShortCodeGenerator::new(self.clone())?.generate()
    }
}

/// 经过完整约束校验的无偏随机短码生成器与格式校验器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShortCodeGenerator {
    options: ShortCodeOptions,
    effective_alphabet: String,
    letters: Vec<u8>,
    digits: Vec<u8>,
    allowed: [bool; 128],
}

impl Default for ShortCodeGenerator {
    fn default() -> Self {
        Self::new(ShortCodeOptions::default()).expect("default short code options are valid")
    }
}

macro_rules! const_usize_getters {
    ($(($name:ident, $doc:literal)),* $(,)?) => {
        $(#[doc = $doc] pub const fn $name(&self) -> usize { self.options.$name })*
    };
}

impl ShortCodeGenerator {
    /// 校验配置并构建短码生成器。
    pub fn new(options: ShortCodeOptions) -> Result<Self, IdError> {
        check_len(options.max_length, 1, MAX_SHORT_CODE_LEN)?;
        check_len(options.min_length, 1, options.max_length)?;
        check_len(options.length, options.min_length, options.max_length)?;
        options.alphabet.validate()?;
        let (effective_alphabet, letters, digits, allowed) = build_effective_alphabet(&options);
        if !(2..=255).contains(&effective_alphabet.len()) {
            return Err(IdError::InvalidAlphabet(
                "need 2..=255 ASCII chars".to_owned(),
            ));
        }
        if options.require_letter_and_digit {
            check_len(options.min_length, 2, options.max_length)?;
            if letters.is_empty() || digits.is_empty() {
                return Err(IdError::InvalidAlphabet("need letter and digit".to_owned()));
            }
        }
        if options.leading_letter && letters.is_empty() {
            return Err(IdError::InvalidAlphabet(
                "leading_letter needs letter".to_owned(),
            ));
        }
        if let Some(ref prefix) = options.prefix {
            super::validate_prefix(prefix)?;
        }
        Ok(Self {
            options,
            effective_alphabet,
            letters,
            digits,
            allowed,
        })
    }

    /// 返回过滤排除字符后的有效字符表。
    pub fn alphabet(&self) -> &str {
        &self.effective_alphabet
    }

    const_usize_getters!(
        (length, "返回默认生成的短码长度。"),
        (min_length, "返回允许的最小短码长度。"),
        (max_length, "返回允许的最大短码长度。"),
    );

    /// 返回可选业务前缀。
    pub fn prefix(&self) -> Option<&str> {
        self.options.prefix.as_deref()
    }

    /// 使用默认长度生成随机短码。
    pub fn generate(&self) -> Result<String, IdError> {
        self.generate_with_length(self.options.length)
    }

    /// 使用指定长度生成满足全部约束的无偏随机短码。
    pub fn generate_with_length(&self, length: usize) -> Result<String, IdError> {
        check_len(length, self.options.min_length, self.options.max_length)?;
        let (mut buf, mut pos) = ([0_u8; 64], 64_usize);
        let mut code = vec![0_u8; length];
        for _ in 0..MAX_REJECTION_ATTEMPTS {
            self.fill_candidate(&mut buf, &mut pos, &mut code)?;
            if !self.options.require_letter_and_digit || has_letter_and_digit(&code) {
                return Ok(self.format_code(code));
            }
        }
        // 极端偏斜字符表下保底补齐字母与数字，避免无限拒绝采样。
        if self.options.leading_letter {
            let digit_pos = 1 + sample_index(&mut buf, &mut pos, length - 1)?;
            code[digit_pos] = self.digits[sample_index(&mut buf, &mut pos, self.digits.len())?];
        } else {
            let letter_pos = sample_index(&mut buf, &mut pos, length)?;
            let offset = sample_index(&mut buf, &mut pos, length - 1)?;
            let digit_pos = offset + usize::from(offset >= letter_pos);
            code[letter_pos] = self.letters[sample_index(&mut buf, &mut pos, self.letters.len())?];
            code[digit_pos] = self.digits[sample_index(&mut buf, &mut pos, self.digits.len())?];
        }
        Ok(self.format_code(code))
    }

    /// 校验输入字符串是否符合当前生成器的前缀、长度、字符集与构成约束。
    pub fn validate(&self, input: &str) -> Result<(), IdError> {
        let body = self.strip_verified_prefix(input)?;
        let o = &self.options;
        check_len(body.len(), o.min_length, o.max_length)?;
        let bytes = body.as_bytes();
        if !bytes.iter().all(|&b| b < 128 && self.allowed[b as usize]) {
            return Err(IdError::InvalidEncoding("invalid character".to_owned()));
        }
        if o.leading_letter && !bytes[0].is_ascii_alphabetic() {
            return Err(IdError::InvalidEncoding(
                "must start with letter".to_owned(),
            ));
        }
        if o.require_letter_and_digit && !has_letter_and_digit(bytes) {
            return Err(IdError::InvalidEncoding("need letter and digit".to_owned()));
        }
        Ok(())
    }

    /// 返回输入字符串是否通过 [`Self::validate`] 校验。
    pub fn is_valid(&self, input: &str) -> bool {
        self.validate(input).is_ok()
    }

    fn strip_verified_prefix<'a>(&self, input: &'a str) -> Result<&'a str, IdError> {
        let Some(expected) = &self.options.prefix else {
            return Ok(input);
        };
        let (actual, rest) = input.split_once('_').unwrap_or(("", ""));
        if actual != expected {
            return Err(IdError::PrefixMismatch {
                expected: expected.clone(),
                actual: actual.to_owned(),
            });
        }
        Ok(rest)
    }

    fn fill_candidate(
        &self,
        buf: &mut [u8; 64],
        pos: &mut usize,
        out: &mut [u8],
    ) -> Result<(), IdError> {
        let alpha = self.effective_alphabet.as_bytes();
        for (i, slot) in out.iter_mut().enumerate() {
            let p = if i == 0 && self.options.leading_letter {
                &self.letters
            } else {
                alpha
            };
            *slot = p[sample_index(buf, pos, p.len())?];
        }
        Ok(())
    }

    fn format_code(&self, code: Vec<u8>) -> String {
        let body = String::from_utf8(code).expect("effective alphabet is pure ASCII");
        match &self.options.prefix {
            Some(prefix) => format!("{prefix}_{body}"),
            None => body,
        }
    }
}

/// 按默认配置生成指定长度的随机短码。
pub fn random_short_code(length: usize) -> Result<String, IdError> {
    ShortCodeOptions::new(length).generate()
}

/// 按自定义配置生成一条随机短码。
pub fn random_short_code_with(options: &ShortCodeOptions) -> Result<String, IdError> {
    options.generate()
}

fn check_len(length: usize, min: usize, max: usize) -> Result<(), IdError> {
    if (min..=max).contains(&length) {
        Ok(())
    } else {
        Err(IdError::InvalidLength { length, min, max })
    }
}

fn build_effective_alphabet(options: &ShortCodeOptions) -> (String, Vec<u8>, Vec<u8>, [bool; 128]) {
    let excluded = options.excluded_chars.as_bytes();
    let mut allowed = [false; 128];
    let mut effective = Vec::with_capacity(options.alphabet.as_str().len());
    let (mut letters, mut digits) = (Vec::new(), Vec::new());
    for &byte in options.alphabet.as_str().as_bytes() {
        if excluded.contains(&byte) || allowed[usize::from(byte)] {
            continue;
        }
        allowed[usize::from(byte)] = true;
        effective.push(byte);
        if byte.is_ascii_alphabetic() {
            letters.push(byte);
        } else if byte.is_ascii_digit() {
            digits.push(byte);
        }
    }
    let text = String::from_utf8(effective).expect("validated ASCII alphabet");
    (text, letters, digits, allowed)
}

fn has_letter_and_digit(bytes: &[u8]) -> bool {
    bytes.iter().any(u8::is_ascii_alphabetic) && bytes.iter().any(u8::is_ascii_digit)
}

fn sample_index(buf: &mut [u8; 64], pos: &mut usize, bound: usize) -> Result<usize, IdError> {
    if bound <= 1 {
        return Ok(0);
    }
    // 通过拒绝采样丢弃无法整除的尾部字节区间，彻底消除模偏差。
    let max_unbiased = (256 / bound) * bound;
    loop {
        if *pos >= buf.len() {
            getrandom::fill(buf).map_err(|e| IdError::RandomUnavailable(e.to_string()))?;
            *pos = 0;
        }
        let value = usize::from(buf[*pos]);
        *pos += 1;
        if value < max_unbiased {
            return Ok(value % bound);
        }
    }
}
