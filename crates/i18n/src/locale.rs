use crate::direction::direction_of_id;
use crate::{I18nError, TextDirection};
use std::fmt;
use std::sync::Arc;
use unic_langid::LanguageIdentifier;

/// 语言标签的长度上限：cookie、账户偏好与目录名都是外部输入，先截断判定再交给解析器。
pub const MAX_LOCALE_BYTES: usize = 64;

/// 规范化后的 BCP 47 标签（如 `zh-CN`），比较与做 cookie 值都用规范写法。
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale(Arc<str>);

/// 外部输入的唯一解析入口。`unic-langid` 0.9 对首位是数字的 4 字符 variant 不查其余字符（`zha-1;q=` 会被接受），也接受 `_` 分隔，所以先限定为 ASCII 字母数字与 `-`，再按 BCP 47 复核 variant 形状。
pub(crate) fn language_id(tag: &str) -> Option<LanguageIdentifier> {
    let tag = tag.trim();
    if tag.is_empty()
        || tag.len() > MAX_LOCALE_BYTES
        || !tag
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'-')
    {
        return None;
    }
    let id = tag.parse::<LanguageIdentifier>().ok()?;
    let variants_valid = id.variants().all(|variant| {
        let bytes = variant.as_str().as_bytes();
        (5..=8).contains(&bytes.len()) || (bytes.len() == 4 && bytes[0].is_ascii_digit())
    });
    variants_valid.then_some(id)
}

impl Locale {
    pub fn parse(tag: &str) -> Result<Self, I18nError> {
        let tag = tag.trim();
        let invalid = || I18nError::InvalidLocale(tag.chars().take(MAX_LOCALE_BYTES).collect());
        let canonical = language_id(tag).ok_or_else(invalid)?.to_string();
        // 少数畸形标签的规范写法再解析会换一种写法：这样的值做 cookie 与比较键都不稳定，按非法处理。
        match canonical.parse::<LanguageIdentifier>() {
            Ok(again) if again.to_string() == canonical => Ok(Self(Arc::from(canonical))),
            _ => Err(invalid()),
        }
    }

    pub fn en() -> Self {
        Self(Arc::from("en"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn direction(&self) -> TextDirection {
        direction_of_id(&self.id())
    }

    pub(crate) fn from_id(id: &LanguageIdentifier) -> Self {
        Self(Arc::from(id.to_string()))
    }

    pub(crate) fn id(&self) -> LanguageIdentifier {
        self.0
            .parse()
            .expect("a Locale holds a canonical language tag")
    }
}

impl Default for Locale {
    fn default() -> Self {
        Self::en()
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl fmt::Debug for Locale {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "Locale({})", self.0)
    }
}
