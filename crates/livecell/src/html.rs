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

    pub(crate) fn from_parts(content: String, assets: Assets) -> Self {
        Self { content, assets }
    }

    pub fn text(value: &str) -> Self {
        Self::dangerously_from_raw(escape_text(value))
    }

    pub fn fragment(children: impl IntoIterator<Item = Html>) -> Self {
        let children: Vec<Html> = children.into_iter().collect();
        let total_len: usize = children.iter().map(|child| child.rendered().len()).sum();
        let mut output = String::with_capacity(total_len);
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

    #[doc(hidden)]
    pub fn __push_escaped_text(output: &mut String, value: &(impl Display + ?Sized)) {
        use std::fmt::Write;
        struct Escaper<'a>(&'a mut String);
        impl Write for Escaper<'_> {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                push_escaped_text(self.0, s);
                Ok(())
            }
        }
        let _ = write!(Escaper(output), "{value}");
    }

    #[doc(hidden)]
    pub fn __push_escaped_attribute(output: &mut String, value: &(impl Display + ?Sized)) {
        use std::fmt::Write;
        struct Escaper<'a>(&'a mut String);
        impl Write for Escaper<'_> {
            fn write_str(&mut self, s: &str) -> std::fmt::Result {
                push_escaped_attribute(self.0, s);
                Ok(())
            }
        }
        let _ = write!(Escaper(output), "{value}");
    }
}

impl Display for Html {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.content)
    }
}

pub(crate) fn push_escaped_text(output: &mut String, value: &str) {
    output.push_str(&kxed_utils::text::escape_html_text(value));
}

pub(crate) fn push_escaped_attribute(output: &mut String, value: &str) {
    output.push_str(&kxed_utils::text::escape_html_attr(value));
}

pub fn escape_text(value: &str) -> String {
    kxed_utils::text::escape_html_text(value).into_owned()
}

pub fn escape_attribute(value: &str) -> String {
    kxed_utils::text::escape_html_attr(value).into_owned()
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

    #[test]
    #[ignore = "manual release microbenchmark for HTML escaping"]
    fn bench_html_escape_hotpaths() {
        use std::hint::black_box;
        use std::time::Instant;
        let clean = "The quick brown fox jumps over the lazy dog 0123456789 ".repeat(8);
        let mixed = "<div class=\"card\" data-name='o&b'>Hello <world> & friends</div>".repeat(6);
        let iters = 200_000usize;
        for (label, input, attr) in [
            ("HTML_ESCAPE_CLEAN", clean.as_str(), false),
            ("HTML_ESCAPE_MIXED_ATTR", mixed.as_str(), true),
        ] {
            let started = Instant::now();
            for _ in 0..iters {
                let out = if attr {
                    escape_attribute(black_box(input))
                } else {
                    escape_text(black_box(input))
                };
                black_box(out);
            }
            let ms = started.elapsed().as_secs_f64() * 1_000.0;
            println!(
                "{label} iters={iters} total_ms={ms:.3} per_op_ns={:.2}",
                ms * 1_000_000.0 / iters as f64
            );
        }
    }
}
