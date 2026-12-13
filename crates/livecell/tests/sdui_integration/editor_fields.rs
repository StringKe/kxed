//! 三个编辑器字段在真实 `LivecellRuntime` 上的往返合同：浏览器写进 field store 的值回到服务端之后，Markdown 预览按新值重新渲染，富文本与代码编辑器把同一段标记当文本送回浏览器。断言只看协议返回的 morph HTML。

use kxed_livecell::sdui::*;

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
async fn patch<'a>(page: &'a mut LiveTest<'_>, path: &str, value: &str) -> &'a str {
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
async fn rich_text_returns_stored_markup_only_as_an_escaped_attribute() {
    let runtime = runtime();
    let mut page = runtime.test("/editors", Viewer::anonymous()).await.unwrap();

    let html = patch(&mut page, "field:note", "<img src=x onerror=alert(1)>").await;
    assert!(
        html.contains("value=\"&lt;img src=x onerror=alert(1)&gt;\""),
        "{html}"
    );
    assert!(!html.contains("<img"), "{html}");
    // 编辑区始终是空元素：内容由 Trix 从 hidden input 载入，服务端不写任何标记。
    let editor = html
        .split_once("toolbar=\"note-toolbar\"")
        .and_then(|(_, rest)| rest.split_once('>'))
        .map(|(_, inner)| inner)
        .expect("trix-editor element");
    assert!(editor.starts_with("</trix-editor>"), "{html}");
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
