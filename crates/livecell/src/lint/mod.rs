//! 整页开发期检查：按整页验收清单里能在渲染结果上机械判断的条目检查 page HTML。
//! `page_warnings` 总是可调用；渲染路径只在 `debug_assertions` 下调用它并 `tracing::warn!`。

mod access;
mod emphasis;
mod heading;
#[cfg(debug_assertions)]
mod report;
mod surface;
mod table;
mod tree;

#[cfg(debug_assertions)]
pub(crate) use report::report_page;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PageRule {
    NestedCard,
    MultiplePrimary,
    MultipleH1,
    HeadingSkip,
    UnlabeledControl,
    EmptyTableWithoutState,
}

impl PageRule {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NestedCard => "NestedCard",
            Self::MultiplePrimary => "MultiplePrimary",
            Self::MultipleH1 => "MultipleH1",
            Self::HeadingSkip => "HeadingSkip",
            Self::UnlabeledControl => "UnlabeledControl",
            Self::EmptyTableWithoutState => "EmptyTableWithoutState",
        }
    }
}

/// `snippet` 是命中元素的开始标签，属性值过长时截断。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageWarning {
    pub rule: PageRule,
    pub message: String,
    pub snippet: String,
}

impl PageWarning {
    fn new(rule: PageRule, message: &str, snippet: &str) -> Self {
        Self {
            rule,
            message: message.to_owned(),
            snippet: snippet.to_owned(),
        }
    }
}

/// 检查一段渲染好的 page HTML，按规则顺序返回命中项。
pub fn page_warnings(html: &str) -> Vec<PageWarning> {
    let doc = tree::Doc::parse(html);
    let mut warnings = Vec::new();
    surface::check(&doc, &mut warnings);
    emphasis::check(&doc, &mut warnings);
    heading::check(&doc, &mut warnings);
    access::check(&doc, &mut warnings);
    table::check(&doc, &mut warnings);
    warnings
}
