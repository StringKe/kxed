//! 高亮语法：同一个枚举既决定 `<code>` 的 Prism `language-*` class，也决定要挂哪一份 Prism component。

use crate::sdui::Script;

/// CodeEditor 支持的 Prism grammar。markup、css、clike 与 javascript 在 `prism.min.js` core 里，其余每种各是一份 component 文件，`PlainText` 不需要任何 grammar。
/// 标 `#[non_exhaustive]`，扩充语法变体不影响下游的匹配分支。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum CodeSyntax {
    #[default]
    PlainText,
    Markup,
    Css,
    Clike,
    JavaScript,
    Rust,
    Json,
    Bash,
    Sql,
    Python,
    Yaml,
    Toml,
}

impl CodeSyntax {
    /// Prism 的 grammar 名。没有 grammar 时取 `none`：Prism 找不到 grammar 会原样输出转义文本，因此纯文本不需要额外分支，也不会在控制台报错。
    pub const fn token(self) -> &'static str {
        match self {
            Self::PlainText => "none",
            Self::Markup => "markup",
            Self::Css => "css",
            Self::Clike => "clike",
            Self::JavaScript => "javascript",
            Self::Rust => "rust",
            Self::Json => "json",
            Self::Bash => "bash",
            Self::Sql => "sql",
            Self::Python => "python",
            Self::Yaml => "yaml",
            Self::Toml => "toml",
        }
    }

    /// `<code>` 上的 class，Prism 按它决定用哪套 grammar 上色。
    pub fn class(self) -> String {
        format!("language-{}", self.token())
    }

    /// 本语法额外需要的 component 脚本。core 自带的四种语法返回 `None`，字段因此只挂当前语法这一份，而不是把七份 component 全塞进页面。
    pub fn component(self) -> Option<Script> {
        match self {
            Self::Rust => Some(crate::sdui::script!(file: "assets/vendor/prism-rust.min.js")),
            Self::Json => Some(crate::sdui::script!(file: "assets/vendor/prism-json.min.js")),
            Self::Bash => Some(crate::sdui::script!(file: "assets/vendor/prism-bash.min.js")),
            Self::Sql => Some(crate::sdui::script!(file: "assets/vendor/prism-sql.min.js")),
            Self::Python => Some(crate::sdui::script!(file: "assets/vendor/prism-python.min.js")),
            Self::Yaml => Some(crate::sdui::script!(file: "assets/vendor/prism-yaml.min.js")),
            Self::Toml => Some(crate::sdui::script!(file: "assets/vendor/prism-toml.min.js")),
            _ => None,
        }
    }
}
