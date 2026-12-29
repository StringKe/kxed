//! 代码 entry：取值原样排进 `<pre><code>`。内容仍经 `Html::text` 转义，代码块只改排版，不改变取值是否可信这件事。

use super::InfolistEntry;
use super::builders::entry_builders;
use super::chrome::{Entry, PreparedEntry};
use crate::sdui::RenderSink;
use crate::sdui::schema::{Closure, ElementKind, IntoClosure};

/// 代码条目：日志、SQL、配置片段这类需要保留空白与换行的取值用它。缺省带复制键，同 Mantine CodeHighlight 的 `withCopyButton`；不要时写 `copyable_if(false)`。
pub struct CodeEntry {
    entry: Entry,
    syntax: Option<Closure<String>>,
    pretty_json: bool,
}

impl CodeEntry {
    pub fn make(name: impl Into<String>) -> Self {
        let mut entry = Entry::new(name, ElementKind::INFOLIST_ENTRY_VALUE);
        entry.copyable = Closure::value(true);
        Self {
            entry,
            syntax: None,
            pretty_json: false,
        }
    }

    /// 代码语法名写成 `data-language`（高亮器的通行属性），同时作为语言标签显示在代码块顶行左端；schema 层不自带高亮。
    pub fn syntax(mut self, syntax: impl IntoClosure<String>) -> Self {
        self.syntax = Some(syntax.into_closure());
        self
    }

    /// 渲染前尝试按 JSON 解析并缩进美化；非合法 JSON 时原样回退显示。
    pub fn pretty_json(mut self) -> Self {
        self.pretty_json = true;
        self
    }
}

impl InfolistEntry for CodeEntry {
    fn entry(&self) -> &Entry {
        &self.entry
    }

    fn has_own_copy_button(&self) -> bool {
        true
    }

    fn value(&self, prepared: &PreparedEntry<'_>, sink: &mut RenderSink<'_>) {
        let raw_text = prepared.state();
        if raw_text.is_empty() {
            prepared.placeholder(sink);
            return;
        }
        let text = if self.pretty_json {
            pretty_json_or_raw(&raw_text)
        } else {
            raw_text
        };
        let class = ElementKind::INFOLIST_CODE.default_classes();
        let syntax = self
            .syntax
            .as_ref()
            .map(|syntax| syntax.get(prepared.ctx()))
            .filter(|syntax| !syntax.is_empty());
        let copyable = prepared.entry().copyable.get(prepared.ctx());
        let text = text.as_str();
        let syntax = syntax.as_deref();
        let body = crate::Lazy::new(|s: &mut RenderSink<'_>| {
            if let Some(syntax) = syntax {
                write_language(syntax, s);
            }
            s.render(crate::view! {
                <pre class={class} tabindex="0" data-language={syntax}><code>{text}</code></pre>
            });
            if copyable {
                super::write_copy_button(prepared, s);
            }
        });
        sink.render(crate::view! {
            <div class="kxed-infolist-code-box">{&body}</div>
        });
    }
}

fn pretty_json_or_raw(raw: &str) -> String {
    serde_json::from_str::<serde_json::Value>(raw.trim())
        .ok()
        .and_then(|value| serde_json::to_string_pretty(&value).ok())
        .unwrap_or_else(|| raw.to_owned())
}

/// 代码块与 JSON 块顶行左端的语言标签，与右端的复制键同一行；排在块前面，块的 CSS 据此给顶行留出高度。
pub(crate) fn write_language(language: &str, sink: &mut RenderSink<'_>) {
    sink.render(crate::view! {
        <span class="kxed-infolist-code-language">{language}</span>
    });
}

entry_builders!(CodeEntry);

#[cfg(test)]
mod tests {
    use super::CodeEntry;
    use crate::sdui::SchemaComponentExt;
    use crate::sdui::infolist::Infolist;
    use crate::sdui::schema::ClosureCtx;
    use serde_json::json;

    #[test]
    fn pretty_json_formats_valid_json_and_falls_back_for_non_json() {
        let record = json!({
            "payload": "{\"b\":2,\"a\":[1,3]}",
            "plain": "SELECT * FROM orders",
            "empty": null
        });
        let infolist = Infolist::make(record)
            .entry(CodeEntry::make("payload").pretty_json())
            .entry(CodeEntry::make("plain").pretty_json())
            .entry(CodeEntry::make("empty").pretty_json().placeholder("空"));

        let html = crate::sdui::infolist::tests::strip_kx_anchors(
            &infolist.render_schema_to_string(&ClosureCtx::empty()),
        );
        let expected_pretty = serde_json::to_string_pretty(&json!({"b": 2, "a": [1, 3]})).unwrap();
        let escaped_pretty = expected_pretty.replace('"', "&quot;");
        assert!(
            html.contains(&format!("<code>{expected_pretty}</code>"))
                || html.contains(&format!("<code>{escaped_pretty}</code>")),
            "{html}"
        );
        assert!(html.contains("<code>SELECT * FROM orders</code>"), "{html}");
        assert!(
            html.contains("<span class=\"kxed-infolist-placeholder\">空</span>"),
            "{html}"
        );
    }
}
