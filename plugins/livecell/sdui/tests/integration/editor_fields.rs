//! 三个编辑器字段在真实 `LivecellRuntime` 上的往返合同：浏览器写进 field store 的值回到
//! 服务端之后，Markdown 预览按新值重新渲染，富文本与代码编辑器把同一段标记当文本送回浏览器。
//! 断言只看协议返回的 morph HTML。

use kxed_livecell_sdui::*;
use serde_json::json;

struct EditorsPage;

impl LiveComponent for EditorsPage {
    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::fragment([
            context.render(RichText::make("note")),
            context.render(CodeEditor::make("snippet").language(CodeLanguage::Rust)),
            context.render(MarkdownEditor::make("body")),
        ])
    }
}

async fn mounted(runtime: &LivecellRuntime, viewer: &Viewer) -> MountedPage {
    runtime.page("/editors", || EditorsPage).unwrap();
    runtime
        .mount("/editors", None, viewer.clone())
        .await
        .unwrap()
}

/// 浏览器写一个字段值：与 runtime 收到的 `data-livecell-model` 回传同形。
fn patch(
    page: &MountedPage,
    event_id: &str,
    path: &str,
    value: serde_json::Value,
) -> ClientMessage {
    ClientMessage {
        version: PROTOCOL_VERSION,
        connection: page.connection.clone(),
        page: page.page.clone(),
        guard: None,
        csrf: page.csrf.clone(),
        revision: page.revision,
        event_id: event_id.to_string(),
        kind: ClientKind::Event,
        target: path.to_string(),
        payload: json!({"value": value}),
        updates: vec![ComponentUpdate {
            path: path.to_string(),
            value,
        }],
        calls: Vec::new(),
    }
}

fn morph_html(message: &ServerMessage) -> &str {
    message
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
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::anonymous();
    let page = mounted(&runtime, &viewer).await;
    let first = page.html.__rendered();
    assert!(
        first.contains("<div class=\"kxed-markdown-preview\"></div>"),
        "{first}"
    );
    assert!(
        first.contains("data-livecell-model=\"field:body\""),
        "{first}"
    );
    assert!(first.contains("data-livecell-debounce=\"400\""), "{first}");

    let response = runtime
        .handle(
            patch(&page, "md", "field:body", json!("# Title\n\n- one")),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&response);
    assert!(html.contains("<h1>Title</h1>"), "{html}");
    assert!(html.contains("<li>one</li>"), "{html}");
    // 源文本仍留在 textarea 里，预览与编辑区读的是同一个 store 值。
    assert!(html.contains("# Title"), "{html}");
}

#[tokio::test]
async fn markdown_written_by_the_browser_never_becomes_markup_in_the_preview() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::anonymous();
    let page = mounted(&runtime, &viewer).await;

    let response = runtime
        .handle(
            patch(
                &page,
                "md",
                "field:body",
                json!("<script>alert(1)</script>\n\n[x](javascript:alert)"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&response);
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
async fn rich_text_returns_stored_markup_only_as_an_escaped_attribute() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::anonymous();
    let page = mounted(&runtime, &viewer).await;

    let response = runtime
        .handle(
            patch(
                &page,
                "note",
                "field:note",
                json!("<img src=x onerror=alert(1)>"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&response);
    assert!(
        html.contains("value=\"&lt;img src=x onerror=alert(1)&gt;\""),
        "{html}"
    );
    assert!(!html.contains("<img"), "{html}");
    // 编辑区始终是空元素：内容由 Trix 从 hidden input 载入，服务端不写任何标记。
    assert!(
        html.contains("toolbar=\"note-toolbar\"></trix-editor>"),
        "{html}"
    );
}

#[tokio::test]
async fn the_code_editor_sends_a_script_tag_back_as_text_in_both_layers() {
    let runtime = LivecellRuntime::default();
    let viewer = Viewer::anonymous();
    let page = mounted(&runtime, &viewer).await;

    let response = runtime
        .handle(
            patch(
                &page,
                "code",
                "field:snippet",
                json!("<script>alert(1)</script>"),
            ),
            &viewer,
        )
        .await
        .unwrap();
    let html = morph_html(&response);
    assert_eq!(
        html.matches("&lt;script&gt;alert(1)&lt;/script&gt;")
            .count(),
        2,
        "{html}"
    );
    assert!(!html.contains("<script>alert(1)</script>"), "{html}");
    assert!(html.contains("class=\"language-rust\""), "{html}");
}
