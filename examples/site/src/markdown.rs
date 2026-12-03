//! 单篇文档的 Markdown 镜像与内容协商：支持 `/docs/.../*.md` 直出与 `Accept: text/markdown` 协商，
//! 剥离内部 HTML 注释并附带 `Content-Type: text/markdown; charset=utf-8`、`Vary: Accept`、`Link: <canonical>; rel="canonical"` 与 blake3 `ETag`。

use crate::library::{decode_path, Doc, Library};
use crate::seo::ORIGIN;
use kxed::axum::extract::{Request, State};
use kxed::axum::http::header::{LINK, VARY};
use kxed::axum::http::{HeaderMap, HeaderValue, Method};
use kxed::axum::middleware::{from_fn_with_state, Next};
use kxed::axum::response::Response;
use kxed::http::accepts_markdown;
use kxed::http::seo::{strip_html_comments, EtaggedMarkdown};
use kxed::plugin::{HttpStage, Plugin, PluginResult, PluginRun};
use std::sync::Arc;

const CACHE_HOUR: &str = "public, max-age=3600";

pub struct MarkdownMirrorPlugin(pub Arc<Library>);

impl Plugin for MarkdownMirrorPlugin {
    async fn start(&mut self, ctx: PluginRun) -> PluginResult {
        let library = Arc::clone(&self.0);
        ctx.http_transform(HttpStage::ApplicationHooks, move |graphs| {
            graphs.map_main(move |router| router.layer(from_fn_with_state(library, negotiate)))
        })
    }
}

async fn negotiate(State(library): State<Arc<Library>>, request: Request, next: Next) -> Response {
    if !matches!(*request.method(), Method::GET | Method::HEAD) {
        return next.run(request).await;
    }
    let decoded = decode_path(request.uri().path());
    if let Some(route) = decoded.strip_suffix(".md") {
        if let Some(doc) = resolve_markdown_doc(&library, route) {
            return markdown_response(doc, request.headers());
        }
        return next.run(request).await;
    }
    let trimmed = decoded.trim_end_matches('/');
    let matched_doc = resolve_markdown_doc(&library, trimmed);
    if let Some(doc) = matched_doc {
        if accepts_markdown(request.headers()) {
            return markdown_response(doc, request.headers());
        }
        let mut response = next.run(request).await;
        append_vary_accept(response.headers_mut());
        return response;
    }
    next.run(request).await
}

fn resolve_markdown_doc<'a>(library: &'a Library, route: &str) -> Option<&'a Doc> {
    if !route.starts_with("/docs/") && !route.starts_with("/examples/") {
        return None;
    }
    let doc = library.doc(route)?;
    let root = library.parent_of(doc).unwrap_or(doc);
    (!root.markdown.is_empty()).then_some(root)
}

pub(crate) fn markdown_response(doc: &Doc, request_headers: &HeaderMap) -> Response {
    let cleaned = strip_html_comments(&doc.markdown);
    let mut response = EtaggedMarkdown::new(cleaned)
        .cache_control(HeaderValue::from_static(CACHE_HOUR))
        .into_response_for(request_headers);
    append_vary_accept(response.headers_mut());
    let link = format!("<{ORIGIN}{}>; rel=\"canonical\"", doc.route);
    if let Ok(value) = HeaderValue::from_str(&link) {
        response.headers_mut().insert(LINK, value);
    }
    response
}

fn append_vary_accept(headers: &mut HeaderMap) {
    let has_accept = headers
        .get_all(VARY)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|token| token.trim().eq_ignore_ascii_case("accept"));
    if !has_accept {
        headers.append(VARY, HeaderValue::from_static("Accept"));
    }
}

#[cfg(test)]
mod tests {
    use super::MarkdownMirrorPlugin;
    use kxed::axum::http::header::{ACCEPT, CONTENT_TYPE, ETAG, IF_NONE_MATCH, LINK, VARY};
    use kxed::axum::http::StatusCode;
    use kxed::plugins::livecell::LivecellPlugin;
    use kxed::plugins::security::SecurityPlugin;
    use kxed::prelude::*;
    use kxed::testing::{ephemeral, TestApp};

    async fn test_app() -> TestApp {
        let library = crate::checked_in_site().library;
        let loader = ephemeral(ConfigLoader::new().root(env!("CARGO_MANIFEST_DIR")));
        let app = App::new()
            .config(loader)
            .plugin(SecurityPlugin::new())
            .plugin(LivecellPlugin::new())
            .plugin(MarkdownMirrorPlugin(library))
            .routes(|router| {
                router.route("/docs/{*path}", get(|| async { "<html>doc</html>" }));
            });
        TestApp::start(app).await.expect("markdown test app starts")
    }

    #[kxed::tokio::test]
    async fn md_mirror_returns_clean_markdown_with_canonical_link_vary_and_etag_304() {
        let app = test_app().await;
        let res = app.get("/docs/guide/procedures.md").send().await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            res.headers().get(CONTENT_TYPE).unwrap(),
            "text/markdown; charset=utf-8"
        );
        assert_eq!(res.headers().get(VARY).unwrap(), "Accept");
        assert_eq!(
            res.headers().get(LINK).unwrap(),
            "<https://kxed.dev/docs/guide/procedures>; rel=\"canonical\""
        );
        let etag = res
            .headers()
            .get(ETAG)
            .expect("etag")
            .to_str()
            .unwrap()
            .to_owned();
        let text = res.text().await.unwrap();
        assert!(text.contains("#[query"), "{text}");
        assert!(!text.contains("<!-- 不编译："), "{text}");

        let revalidated = app
            .get("/docs/guide/procedures.md")
            .header(IF_NONE_MATCH.as_str(), &etag)
            .send()
            .await;
        assert_eq!(revalidated.status(), StatusCode::NOT_MODIFIED);
    }

    #[kxed::tokio::test]
    async fn accept_text_markdown_negotiates_clean_markdown_while_html_passes_through() {
        let app = test_app().await;
        let md = app
            .get("/docs/guide/start")
            .header(ACCEPT.as_str(), "text/markdown, text/html;q=0.8")
            .send()
            .await;
        assert_eq!(md.status(), StatusCode::OK);
        assert_eq!(
            md.headers().get(CONTENT_TYPE).unwrap(),
            "text/markdown; charset=utf-8"
        );
        assert_eq!(md.headers().get(VARY).unwrap(), "Accept");
        assert_eq!(
            md.headers().get(LINK).unwrap(),
            "<https://kxed.dev/docs/guide/start>; rel=\"canonical\""
        );

        let html = app
            .get("/docs/guide/start")
            .header(ACCEPT.as_str(), "text/html")
            .send()
            .await;
        assert_eq!(html.status(), StatusCode::OK);
        assert_eq!(html.headers().get(VARY).unwrap(), "Accept");
        assert_eq!(html.text().await.unwrap(), "<html>doc</html>");
    }
}
