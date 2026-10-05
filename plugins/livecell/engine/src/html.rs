use crate::{Assets, Script, Style};
use std::fmt::{Display, Formatter};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Html {
    content: String,
    assets: Assets,
}

impl Html {
    /// 原样输出，不做任何转义：内容含用户输入时就是 XSS。
    /// 只用于框架生成或常量标记；用户文本走 [`Html::text`] 或类型化元素。
    pub fn dangerously_from_raw(value: impl Into<String>) -> Self {
        Self {
            content: value.into(),
            assets: Assets::default(),
        }
    }

    pub fn text(value: &str) -> Self {
        Self::dangerously_from_raw(escape_text(value))
    }

    pub fn fragment(children: impl IntoIterator<Item = Html>) -> Self {
        let mut output = String::new();
        let mut assets = Assets::default();
        for child in children {
            output.push_str(child.rendered());
            assets.extend(child.assets());
        }
        Self {
            content: output,
            assets,
        }
    }

    pub fn style(mut self, style: Style) -> Self {
        self.assets = std::mem::take(&mut self.assets).styles([style]);
        self
    }

    pub fn script(mut self, script: Script) -> Self {
        self.assets = std::mem::take(&mut self.assets).scripts([script]);
        self
    }

    pub fn with_assets(mut self, assets: &Assets) -> Self {
        self.assets.extend(assets);
        self
    }

    pub fn assets(&self) -> &Assets {
        &self.assets
    }

    pub(crate) fn rendered(&self) -> &str {
        &self.content
    }

    /// SDUI 与 host adapter 拼接已渲染片段用；应用代码经 `Display` 或 `into_string` 取输出。
    #[doc(hidden)]
    pub fn __rendered(&self) -> &str {
        &self.content
    }

    pub fn into_string(self) -> String {
        self.content
    }
}

impl Display for Html {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.content)
    }
}

pub fn escape_text(value: &str) -> String {
    escape(value, false)
}

pub fn escape_attribute(value: &str) -> String {
    escape(value, true)
}

fn escape(value: &str, attribute: bool) -> String {
    let mut output = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' if attribute => output.push_str("&quot;"),
            '\'' if attribute => output.push_str("&#39;"),
            _ => output.push(character),
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_text_without_changing_quotes() {
        assert_eq!(escape_text("<a>&\"'"), "&lt;a&gt;&amp;\"'");
    }

    #[test]
    fn escapes_attribute_quotes() {
        assert_eq!(escape_attribute("<a>&\"'"), "&lt;a&gt;&amp;&quot;&#39;");
    }
}
