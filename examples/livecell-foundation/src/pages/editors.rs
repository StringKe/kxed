//! 编辑器页：Trix 富文本、Prism 代码编辑器与服务端 Markdown 各一个。三份 vendor 资产
//! 由字段自己带上，页面不登记脚本；Markdown 预览在服务端渲染，因此跟着 live 往返走。

use kxed::plugins::livecell::elements::{HtmlButton, HtmlH1, HtmlP, HtmlSection, ToHtml};
use kxed::plugins::livecell::sdui::{
    CodeEditor, CodeLanguage, ComponentEvent, ComponentFuture, EventContext, Html, LiveComponent,
    LiveError, MarkdownEditor, RenderContext, RichText, RichTextTool, Rule, SchemaRender,
    Validator,
};
use kxed::serde_json;

const TOOLS: &[RichTextTool] = &[
    RichTextTool::Bold,
    RichTextTool::Italic,
    RichTextTool::Link,
    RichTextTool::Heading,
    RichTextTool::BulletList,
    RichTextTool::Undo,
    RichTextTool::Redo,
];

/// 富文本正文。Trix 产出的 HTML 是浏览器来的不可信输入，只写进 hidden input 的
/// value 属性，页面不把它当 trusted HTML 渲染回去。
fn body() -> RichText {
    RichText::make("body")
        .label("Body")
        .toolbar(TOOLS)
        .helper_text("Trix writes escaped HTML into the hidden input")
}

/// 代码片段。首屏 `<code>` 是转义后的纯文本，上色由浏览器端 Prism 完成。
fn snippet() -> CodeEditor {
    CodeEditor::make("snippet")
        .label("Snippet")
        .language(CodeLanguage::Rust)
        .line_numbers()
        .rows(6u16)
        .value("fn main() {\n    println!(\"kxed\");\n}")
}

/// 发布说明。必填加最短长度，两条规则同时写出浏览器约束属性与服务端判定。
fn release_notes() -> MarkdownEditor {
    MarkdownEditor::make("release_notes")
        .label("Release notes")
        .rule(Rule::required())
        .rule(Rule::min_length(8))
        .rows(6u16)
}

fn validator() -> Validator {
    Validator::new().field(&release_notes())
}

/// 三个编辑器共用一份服务端镜像。页面因此不必信任浏览器发来的整份 store，
/// 校验与保存计数都读它。
pub struct EditorsPage {
    form: serde_json::Value,
    saves: u64,
}

impl Default for EditorsPage {
    fn default() -> Self {
        Self {
            form: serde_json::json!({}),
            saves: 0,
        }
    }
}

impl LiveComponent for EditorsPage {
    fn title(&self) -> Option<String> {
        Some("Editors".to_string())
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            if let Some(field) = event.target.strip_prefix("field:") {
                self.form[field] = event.payload["value"].clone();
                return Ok(());
            }
            match event.target.as_str() {
                "save" if !validator().report(&self.form, context) => Ok(()),
                "save" => {
                    self.saves += 1;
                    context.notify("success", format!("Saved {} time(s)", self.saves));
                    Ok(())
                }
                target => Err(LiveError::not_found(format!("unknown event {target}"))),
            }
        })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        HtmlSection::new()
            .child(HtmlH1::new().child(Html::text("Editors")))
            .child(context.render(body()))
            .child(context.render(snippet()))
            .child(context.render(release_notes()))
            .child(
                HtmlButton::new()
                    .r#type("button")
                    .data("livecell-click", "save")
                    .child(Html::text("Save")),
            )
            .child(
                HtmlP::new()
                    .data("editor-saves", self.saves.to_string())
                    .child(Html::text(&format!("saves {}", self.saves))),
            )
            .to_html()
    }
}
