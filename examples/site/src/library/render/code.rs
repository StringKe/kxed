//! 代码块与图示块的 HTML。

use super::demo::{demo_box, fence_demo};
use super::highlight::highlight;
use super::slug::escape;
use super::types::DemoBlock;
use crate::layout::icons;
use pulldown_cmark::CodeBlockKind;

/// 正在读的代码块：语言、`demo=` 登记的示例名与累积的正文。
#[derive(Default)]
pub(super) struct Fence {
    language: String,
    demo: Option<String>,
    pub(super) body: String,
}

impl Fence {
    pub(super) fn open(kind: &CodeBlockKind<'_>) -> Self {
        match kind {
            CodeBlockKind::Fenced(info) => Self {
                language: fence_language(info),
                demo: fence_demo(info),
                body: String::new(),
            },
            CodeBlockKind::Indented => Self::default(),
        }
    }

    /// 代码块的 HTML；带 `demo=` 的包进示例框，名字与源码记进 `demos`，供启动时与示例源码核对。
    pub(super) fn close(self, demos: &mut Vec<DemoBlock>) -> String {
        let block = if self.language == "mermaid" {
            diagram(&self.body)
        } else {
            code_block(&self.language, &self.body)
        };
        let Some(name) = self.demo else {
            return block;
        };
        let html = demo_box(&name, &block);
        let code = self.body.strip_suffix('\n').unwrap_or(&self.body);
        demos.push(DemoBlock {
            name,
            code: code.to_owned(),
        });
        html
    }
}

/// 代码块顶部一条细栏：左边是语言标签，右边是一键复制按钮（runtime 的 `data-livecell-copy` 写剪贴板，站点脚本的 `siteCopy` 切换「已复制」状态）。
pub fn code_block(language: &str, body: &str) -> String {
    let body = body.strip_suffix('\n').unwrap_or(body);
    let label = if language.is_empty() {
        "text"
    } else {
        language
    };
    format!(
        "<div class=\"site-code\" data-language=\"{label}\"><div class=\"site-code-bar\"><span class=\"site-code-lang\">{name}</span><button type=\"button\" class=\"site-code-copy\" data-livecell-copy=\"{copy}\" x-data=\"siteCopy\" x-on:click=\"copy()\" x-bind:aria-label=\"label()\" x-bind:data-copied=\"copiedAttr()\" aria-label=\"复制代码\">{icon}<span class=\"site-code-copied\" x-show=\"done\" x-cloak>{check}</span><span class=\"site-code-copy-text\" x-text=\"shortLabel()\">复制</span></button></div><pre><code class=\"language-{label}\">{code}</code></pre></div>",
        label = escape(label),
        name = escape(&language_name(label)),
        copy = escape(body),
        code = highlight(label, body),
        icon = COPY_ICON,
        check = CHECK_ICON,
    )
}

/// 代码块的语言取 info string 的第一个词；`text input` 是读者要输入的帧，单独成「input」，栏上不与预期输出混称。
fn fence_language(info: &str) -> String {
    let mut words = info.split([' ', ',']);
    let language = words.next().unwrap_or_default();
    if language == "text" && words.next() == Some("input") {
        "input".to_owned()
    } else {
        language.to_owned()
    }
}

/// 栏上显示的语言名：常见语言用通行写法，输出与未标注的块叫「输出」，输入叫「输入」，其余原样。
fn language_name(language: &str) -> String {
    match language {
        "rust" | "rs" => "Rust".to_owned(),
        "toml" => "TOML".to_owned(),
        "bash" | "sh" | "shell" | "zsh" | "console" => "Shell".to_owned(),
        "json" | "jsonc" => "JSON".to_owned(),
        "yaml" | "yml" => "YAML".to_owned(),
        "sql" => "SQL".to_owned(),
        "ts" | "tsx" | "typescript" => "TypeScript".to_owned(),
        "js" | "jsx" | "javascript" => "JavaScript".to_owned(),
        "java" => "Java".to_owned(),
        "php" => "PHP".to_owned(),
        "text" | "txt" | "" => "输出".to_owned(),
        "input" => "输入".to_owned(),
        other => other.to_owned(),
    }
}

/// `mermaid` 代码块：浏览器脚本按需把 `data-source` 画成 SVG，顶栏常驻放大检视入口。
pub fn diagram(body: &str) -> String {
    let body = body.strip_suffix('\n').unwrap_or(body);
    format!(
        "<div class=\"site-diagram\"><div class=\"site-diagram-bar\"><span class=\"site-diagram-label\">架构图示</span><button type=\"button\" class=\"site-diagram-zoom\" aria-label=\"放大检视架构图\">{zoom}<span class=\"site-diagram-zoom-text\">放大检视</span></button></div><div class=\"site-mermaid\" role=\"img\" aria-label=\"图示\" data-source=\"{source}\"><pre>{source}</pre></div></div>",
        source = escape(body),
        zoom = icons::ZOOM_IN,
    )
}

const COPY_ICON: &str = "<svg class=\"site-code-icon\" x-show=\"idle()\" viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><rect x=\"8\" y=\"8\" width=\"12\" height=\"12\" rx=\"2\"/><path d=\"M16 8V6a2 2 0 0 0-2-2H6a2 2 0 0 0-2 2v8a2 2 0 0 0 2 2h2\"/></svg>";
const CHECK_ICON: &str = "<svg class=\"site-code-icon\" viewBox=\"0 0 24 24\" width=\"1em\" height=\"1em\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\" aria-hidden=\"true\"><path d=\"M5 12l5 5L20 7\"/></svg>";
