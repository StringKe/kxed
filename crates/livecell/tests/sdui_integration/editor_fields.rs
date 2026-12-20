//! 三个编辑器字段在真实 `LivecellRuntime` 上的往返合同：浏览器写进 field store 的值回到服务端之后，Markdown 预览按新值重新渲染，富文本与代码编辑器把同一段标记当文本送回浏览器。断言只看协议返回的 morph HTML。

use kxed_livecell::sdui::*;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

struct EditorsPage;

impl LiveComponent for EditorsPage {
    async fn event(&mut self, _event: ComponentEvent, _ctx: &mut EventCtx<'_>) -> LiveResult {
        Ok(())
    }

    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        (
            ctx.render(RichText::make("note")),
            ctx.render(CodeEditor::make("snippet").syntax(CodeSyntax::Rust)),
            ctx.render(MarkdownEditor::make("body")),
        )
    }
}

fn runtime() -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime.page("/editors", || EditorsPage).unwrap();
    runtime
}

/// 浏览器写一个字段值：与 runtime 收到的 `data-livecell-model` 回传同形。
async fn patch<'a>(page: &'a mut LiveTest<'_>, path: &str, value: impl Into<Value>) -> &'a str {
    let value: Value = value.into();
    let response = page.set(path, value).sync().await.unwrap();
    response
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Morph { html, .. } => Some(html.as_str()),
            _ => None,
        })
        .expect("morph effect")
}

#[tokio::test]
async fn the_markdown_preview_follows_the_value_the_browser_wrote() {
    let runtime = runtime();
    let mut page = runtime.test("/editors", Viewer::anonymous()).await.unwrap();
    page.assert_see("<div class=\"kxed-markdown-preview\"")
        .assert_see("data-livecell-model=\"field:body\"")
        .assert_see("data-livecell-debounce=\"400\"");
    let preview = page
        .html()
        .split_once("<div class=\"kxed-markdown-preview\"")
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(_, inner)| inner)
        .expect("markdown preview container");
    assert!(
        preview.starts_with("<!--kx:t--><!--/kx:t--></div>"),
        "{}",
        page.html()
    );

    let html = patch(&mut page, "field:body", "# Title\n\n- one").await;
    assert!(html.contains("<h1>Title</h1>"), "{html}");
    assert!(html.contains("<li>one</li>"), "{html}");
    // 源文本仍留在 textarea 里，预览与编辑区读的是同一个 store 值。
    assert!(html.contains("# Title"), "{html}");
}

#[tokio::test]
async fn markdown_written_by_the_browser_never_becomes_markup_in_the_preview() {
    let runtime = runtime();
    let mut page = runtime.test("/editors", Viewer::anonymous()).await.unwrap();

    let html = patch(
        &mut page,
        "field:body",
        "<script>alert(1)</script>\n\n[x](javascript:alert)",
    )
    .await;
    // 源文本原样留在 textarea 里，因此危险形状的判定只对预览那一段成立。
    let preview = html
        .split_once("kxed-markdown-preview")
        .expect("preview section")
        .1;
    assert!(!preview.contains("<script"), "{preview}");
    assert!(!preview.contains("javascript:"), "{preview}");
    assert!(!preview.contains("<a "), "{preview}");
    assert!(preview.contains("<p>x</p>"), "{preview}");
    // 编辑区仍然拿得到作者写的源文本，只是按文本转义。
    assert!(
        html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"),
        "{html}"
    );
}

#[tokio::test]
async fn rich_text_returns_the_stored_document_only_as_an_escaped_attribute() {
    let runtime = runtime();
    let mut page = runtime.test("/editors", Viewer::anonymous()).await.unwrap();

    let text = json!({"type": "text", "text": "<img src=x onerror=alert(1)>"});
    let document = json!({"type": "doc", "content": [{"type": "paragraph", "content": [text]}]});
    let html = patch(&mut page, "field:note", document).await;
    let (_, carrier) = html
        .split_once("id=\"note-value\"")
        .expect("the value carrier");
    let (carrier, _) = carrier.split_once('>').expect("the carrier tag ends");
    assert!(carrier.contains("{&quot;"), "{carrier}");
    assert!(
        carrier.contains("&lt;img src=x onerror=alert(1)&gt;"),
        "{carrier}"
    );
    assert!(!html.contains("<img"), "{html}");
}

struct ImagesPage;

impl LiveComponent for ImagesPage {
    fn render(&self, ctx: RenderCtx<'_>) -> impl kxed_livecell::RenderSsr {
        let field = |name: &str| {
            RichText::make(name)
                .toolbar(&[RichTextTool::Image])
                .image_upload_context("site", "42")
        };
        (
            ctx.render(field("body").image_url("/media/{token}")),
            ctx.render(field("plain")),
            ctx.render(field("gone").image_url("/media/{token}").hidden()),
        )
    }
}

#[tokio::test]
async fn image_uploads_carry_the_declared_context_only_while_the_tool_is_usable() {
    let runtime = LivecellRuntime::default();
    runtime.page("/images", || ImagesPage).unwrap();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let log = seen.clone();
    runtime.set_upload_handler(UploadHandler::new_with_ctx(move |request, ctx| {
        log.lock().unwrap().push((request.field, ctx.metadata));
        async {
            Ok(UploadedFile {
                token: "a.png".to_string(),
                name: "a.png".to_string(),
                content_type: "image/png".to_string(),
                size: 3,
            })
        }
    }));
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/images", None, viewer.clone())
        .await
        .unwrap();
    for field in ["field:body", "field:plain", "field:gone"] {
        let credentials = UploadCredentials {
            page: mounted.page.clone(),
            connection: mounted.connection.clone(),
            csrf: mounted.csrf.clone(),
            revision: mounted.revision,
            field: field.to_string(),
            name: "a.png".to_string(),
            content_type: "image/png".to_string(),
        };
        runtime
            .upload(credentials, b"png".to_vec(), &viewer)
            .await
            .unwrap();
    }
    let declared = BTreeMap::from([("site".to_string(), "42".to_string())]);
    assert_eq!(
        *seen.lock().unwrap(),
        [
            ("field:body".to_string(), declared),
            ("field:plain".to_string(), BTreeMap::new()),
            ("field:gone".to_string(), BTreeMap::new()),
        ]
    );
}

#[tokio::test]
async fn the_code_editor_sends_a_script_tag_back_as_text_in_both_layers() {
    let runtime = runtime();
    let mut page = runtime.test("/editors", Viewer::anonymous()).await.unwrap();

    let html = patch(&mut page, "field:snippet", "<script>alert(1)</script>").await;
    assert_eq!(
        html.matches("&lt;script&gt;alert(1)&lt;/script&gt;")
            .count(),
        2,
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"), "{html}");
    assert!(html.contains("class=\"language-rust\""), "{html}");
}
