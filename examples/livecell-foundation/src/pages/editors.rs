//! 编辑器页：包含富文本、Prism 代码编辑器与服务端 Markdown，脚本与样式由字段按需携带，Markdown 预览在服务端经 live 往返渲染。

use kxed::plugins::livecell::sdui::{
    CodeEditor, CodeSyntax, ComponentEvent, EventCtx, LiveComponent, LiveError, LiveResult,
    MarkdownEditor, RenderCtx, RenderSsr, RichText, RichTextTool, Rule, SchemaRender, Validator,
};
use kxed::serde_json;
use kxed::view::view;

const TOOLS: &[RichTextTool] = &[
    RichTextTool::Bold,
    RichTextTool::Italic,
    RichTextTool::Link,
    RichTextTool::Heading2,
    RichTextTool::BulletList,
    RichTextTool::Image,
    RichTextTool::Undo,
    RichTextTool::Redo,
];

/// 富文本正文：取值是文档 JSON，保存时按这里选的工具校验，没选的节点与标记一律被拒。
/// 链接可以填网址，也可以选一个站内页面，后者只存页面的标识。图片经上传端点换成 token，文档里只存 token。
/// 单用户演示只检查图片 token 的形状；多租户应用改用 `image_verify_token` 验签。
fn body() -> RichText {
    let pages = [("editors", "Editors"), ("widgets", "Widgets")]
        .map(|(value, label)| (value.to_string(), label.to_string()));
    RichText::make("body")
        .label("Body")
        .toolbar(TOOLS)
        .link_targets("Page", pages.to_vec())
        .image_url(crate::upload::IMAGE_URL)
        .image_max_size_bytes(crate::upload::MAX_UPLOAD_BYTES)
        .image_unverified_tokens()
        .helper_text("Saved as a document JSON; images are stored as upload tokens")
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
    Validator::new().field(&body()).field(&release_notes())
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

    fn render(&self, ctx: RenderCtx<'_>) -> impl RenderSsr {
        let saves = self.saves;
        view! {
            <section>
                <h1>"Editors"</h1>
                {(
                    ctx.render(body()),
                    ctx.render(snippet()),
                    ctx.render(release_notes()),
                )}
                <button type="button" data-livecell-click="save">"Save"</button>
                <p data-editor-saves={saves.to_string()}>{format!("saves {saves}")}</p>
            </section>
        }
    }
}
