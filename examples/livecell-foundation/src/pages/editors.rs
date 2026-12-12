//! 编辑器页：包含 Trix 富文本、Prism 代码编辑器与服务端 Markdown，vendor 资产由字段按需携带，Markdown 预览在服务端经 live 往返渲染。

use kxed::plugins::livecell::sdui::{
    CodeEditor, CodeSyntax, ComponentEvent, EventCtx, Lazy, LiveComponent, LiveError, LiveResult,
    MarkdownEditor, RenderCtx, RenderSink, RenderSsr as _, RichText, RichTextTool, Rule,
    SchemaRender, Validator,
};
use kxed::serde_json;
use kxed::view::view;

const TOOLS: &[RichTextTool] = &[
    RichTextTool::Bold,
    RichTextTool::Italic,
    RichTextTool::Link,
    RichTextTool::Heading,
    RichTextTool::BulletList,
    RichTextTool::Undo,
    RichTextTool::Redo,
];

/// 富文本正文：Trix 产出的 HTML 属于浏览器不可信输入，仅写入隐藏域 `value` 属性，不当作可信 HTML 原样回显。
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
        .syntax(CodeSyntax::Rust)
        .with_line_numbers()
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

/// 三个编辑器共用一份服务端表单镜像，校验与保存计数均以服务端镜像为准。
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

    async fn event(&mut self, event: ComponentEvent, ctx: &mut EventCtx<'_>) -> LiveResult {
        if let Some(field) = event.target.strip_prefix("field:") {
            self.form[field] = event.payload["value"].clone();
            return Ok(());
        }
        match event.target.as_str() {
            "save" if !validator().report(&self.form, ctx) => Ok(()),
            "save" => {
                self.saves += 1;
                ctx.notify("success", format!("Saved {} time(s)", self.saves));
                Ok(())
            }
            target => Err(LiveError::not_found(format!("unknown event {target}"))),
        }
    }

    fn render(&self, ctx: RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let saves = self.saves;
        view! {
            <section>
                <h1>"Editors"</h1>
                {Lazy::new(|sink: &mut RenderSink<'_>| {
                    ctx.render(body(), sink);
                    ctx.render(snippet(), sink);
                    ctx.render(release_notes(), sink);
                })}
                <button type="button" data-livecell-click="save">"Save"</button>
                <p data-editor-saves={saves.to_string()}>{format!("saves {saves}")}</p>
            </section>
        }
        .render_to(sink);
    }
}
