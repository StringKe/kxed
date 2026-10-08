use crate::I18nError;
use std::fmt;
use std::sync::Arc;
use unic_langid::LanguageIdentifier;

/// 语言标签的长度上限：cookie、账户偏好与目录名都是外部输入，先截断判定再交给解析器。
pub const MAX_LOCALE_BYTES: usize = 64;

/// 规范化后的 BCP 47 标签（如 `zh-CN`），比较与做 cookie 值都用规范写法。
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Locale(Arc<str>);

impl Locale {
    pub fn parse(tag: &str) -> Result<Self, I18nError> {
        let tag = tag.trim();
        let invalid = || I18nError::InvalidLocale(tag.chars().take(MAX_LOCALE_BYTES).collect());
        if tag.is_empty() || tag.len() > MAX_LOCALE_BYTES {
            return Err(invalid());
        }
        let canonical = tag
            .parse::<LanguageIdentifier>()
            .map_err(|_| invalid())?
            .to_string();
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
