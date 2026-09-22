//! `CodeEditor` 字段：textarea 承担输入、校验与提交，Prism 高亮层叠在它下面只负责显示。
//! DOM 契约与 `assets/codeeditor.css` 逐条对应，两层的字体与 padding 由那份 CSS 保证同源。

mod language;
mod render;
mod runtime;
#[cfg(test)]
mod tests;

pub use language::CodeLanguage;

use crate::schema::{field::Field, field_api::field_builders, Closure, ElementKind, IntoClosure};
use crate::Assets;

/// 缩进默认两个空格，与 codeeditor.css 的 `tab-size: 2` 对齐：
/// 从空格缩进切到 tab 缩进时，同一份代码的视觉宽度不变。
const DEFAULT_INDENT: u16 = 2;

/// 缩进宽度的上限，超出没有实际用途，只会让一次 Tab 插入一大段空白。
const MAX_INDENT: u16 = 16;

/// 带 Prism 语法高亮的代码输入框。控件是一个网格：可选的行号列在左，
/// 右侧把只读的高亮层与真正接收输入的 textarea 叠在同一个网格区域。
pub struct CodeEditor {
    pub(super) field: Field,
    value: Closure<String>,
    language: CodeLanguage,
    rows: Closure<u16>,
    line_numbers: Closure<bool>,
    indent: Closure<String>,
}

impl CodeEditor {
    pub fn make(name: impl IntoClosure<String>) -> Self {
        let mut field = Field::new(name, ElementKind::CODE_EDITOR);
        field.assets = Assets::default()
            .styles([crate::style!(file: "assets/codeeditor.css")])
            .scripts([crate::script!(file: "assets/vendor/prism.min.js")]);
        Self {
            field,
            value: Closure::value(String::new()),
            language: CodeLanguage::PlainText,
            rows: Closure::value(12),
            line_numbers: Closure::value(false),
            indent: indent_closure(Closure::value(DEFAULT_INDENT)),
        }
    }

    /// store 缺席时的初始代码。store 命中时以 store 为准，与其他字段一致。
    pub fn value(mut self, value: impl IntoClosure<String>) -> Self {
        self.value = value.into_closure();
        self
    }

    /// 选定高亮语言，同时只挂这一种语言需要的 Prism component。
    /// 语言不是 `Closure`：component 脚本要在渲染之前就登记进字段资源，渲染期再选已经晚了。
    pub fn language(mut self, language: CodeLanguage) -> Self {
        self.language = language;
        self.field.assets = std::mem::take(&mut self.field.assets).scripts(language.component());
        self
    }

    /// textarea 的初始行数。实际高度还受 codeeditor.css 的 min-height 与 max-height 约束。
    pub fn rows(mut self, rows: impl IntoClosure<u16>) -> Self {
        self.rows = rows.into_closure();
        self
    }

    pub fn line_numbers(self) -> Self {
        self.line_numbers_if(true)
    }

    pub fn line_numbers_if(mut self, line_numbers: impl IntoClosure<bool>) -> Self {
        self.line_numbers = line_numbers.into_closure();
        self
    }

    /// 一次 Tab 插入的空格数，取值收敛到 1..=16。
    pub fn indent_size(mut self, size: impl IntoClosure<u16>) -> Self {
        self.indent = indent_closure(size.into_closure());
        self
    }

    /// 改用制表符缩进。渲染宽度由 CSS 的 `tab-size` 决定，这里只负责插入字符。
    pub fn indent_with_tabs(mut self) -> Self {
        self.indent = Closure::value("\t".to_string());
        self
    }
}

fn indent_closure(size: Closure<u16>) -> Closure<String> {
    Closure::new(move |ctx| " ".repeat(usize::from(size.get(ctx).clamp(1, MAX_INDENT))))
}

field_builders!(CodeEditor);
