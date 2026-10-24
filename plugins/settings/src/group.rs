use serde::de::DeserializeOwned;
use serde::Serialize;

/// 一组运行期设置：一个结构体是 `kxed_settings` 里的一行，整组读、整组带版本写。通常写 `#[derive(SettingsGroup)]`，还要实现 `Serialize`、`Deserialize` 与 `Default`；
/// 没有写过的组读到 `Default`。serde 跳过的字段存不下来，派生要求它同时写 `#[settings(skip)]`：
/// ```compile_fail
/// use kxed_plugin_settings::SettingsGroup;
/// use serde::{Deserialize, Serialize};
///
/// #[derive(SettingsGroup, Serialize, Deserialize, Default)]
/// struct Billing {
///     #[serde(skip)]
///     cache: String,
/// }
/// ```
pub trait SettingsGroup: Serialize + DeserializeOwned + Default + Send + Sync + 'static {
    /// 组名，`kxed_settings` 的主键：1 到 64 字节的 `[a-z0-9_.-]`。
    const NAME: &'static str;
    /// 设置页的标题。
    const LABEL: &'static str;
    /// 标题的应用目录 key：给出时设置页按页面语言取文案，`LABEL` 只用于日志与没有语言的场合。
    const LABEL_KEY: Option<&'static str> = None;
    /// 设置页按顺序渲染的字段；`#[settings(skip)]` 的字段不在其中，照常存取。
    const FIELDS: &'static [SettingsField];
}

/// 设置页上的一个字段，由 `#[derive(SettingsGroup)]` 生成。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SettingsField {
    name: &'static str,
    label: &'static str,
    pub(crate) label_key: Option<&'static str>,
    help: Option<&'static str>,
    pub(crate) help_key: Option<&'static str>,
    kind: SettingsFieldKind,
    optional: bool,
}

/// 字段的取值类型，决定设置页用开关、数字框还是文本框。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum SettingsFieldKind {
    Bool,
    Integer,
    Float,
    Text,
}

impl SettingsField {
    pub const fn new(name: &'static str, label: &'static str, kind: SettingsFieldKind) -> Self {
        Self {
            name,
            label,
            label_key: None,
            help: None,
            help_key: None,
            kind,
            optional: false,
        }
    }

    #[must_use]
    pub const fn help(mut self, help: &'static str) -> Self {
        self.help = Some(help);
        self
    }

    /// 标签的应用目录 key，设置页按页面语言取文案。
    #[must_use]
    pub const fn label_key(mut self, key: &'static str) -> Self {
        self.label_key = Some(key);
        self
    }

    /// 说明的应用目录 key，设置页按页面语言取文案。
    #[must_use]
    pub const fn help_key(mut self, key: &'static str) -> Self {
        self.help_key = Some(key);
        self
    }

    /// `Option` 字段：设置页留空时存 `null`。
    #[must_use]
    pub const fn optional(mut self) -> Self {
        self.optional = true;
        self
    }

    /// 结构体字段名，也是存储里的 JSON 键。
    pub const fn name(&self) -> &'static str {
        self.name
    }

    pub const fn label(&self) -> &'static str {
        self.label
    }

    pub const fn help_text(&self) -> Option<&'static str> {
        self.help
    }

    pub const fn kind(&self) -> SettingsFieldKind {
        self.kind
    }

    pub const fn is_optional(&self) -> bool {
        self.optional
    }
}
