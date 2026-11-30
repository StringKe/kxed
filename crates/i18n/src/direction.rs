use std::fmt;
use unic_langid::LanguageIdentifier;

/// 文字书写方向：用于 `<html dir>` 与 RTL 双向文本隔离判定。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextDirection {
    #[default]
    Ltr,
    Rtl,
}

impl TextDirection {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ltr => "ltr",
            Self::Rtl => "rtl",
        }
    }

    pub const fn is_rtl(self) -> bool {
        matches!(self, Self::Rtl)
    }

    pub const fn is_ltr(self) -> bool {
        matches!(self, Self::Ltr)
    }
}

impl AsRef<str> for TextDirection {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for TextDirection {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

const RTL_SCRIPTS: &[&str] = &[
    "Arab", "Hebr", "Syrc", "Thaa", "Nkoo", "Adlm", "Mend", "Rohg",
];

const RTL_LANGUAGES: &[&str] = &[
    "ar", "he", "iw", "fa", "ur", "ps", "sd", "yi", "ji", "dv", "ug", "ku", "ckb", "syr", "nqo",
];

/// 按 BCP 47 规范判定书写方向：显式 script 优先级高于主语言（如 `uz-Arab` 为 RTL，`ar-Latn` 与 `ku-Latn` 为 LTR）。
pub(crate) fn direction_of_id(id: &LanguageIdentifier) -> TextDirection {
    if let Some(script) = id.script {
        return if RTL_SCRIPTS.contains(&script.as_str()) {
            TextDirection::Rtl
        } else {
            TextDirection::Ltr
        };
    }
    if RTL_LANGUAGES.contains(&id.language.as_str()) {
        TextDirection::Rtl
    } else {
        TextDirection::Ltr
    }
}
