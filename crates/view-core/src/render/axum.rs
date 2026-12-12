use super::ssr::RenderSsrExt;
use super::view::{CompiledView, EvalMode};
use axum::response::{Html, IntoResponse, Response};

impl<F> IntoResponse for CompiledView<F>
where
    F: Fn(EvalMode<'_, '_>),
{
    fn into_response(self) -> Response {
        Html(self.render_to_clean_string()).into_response()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block::WireTemplateId;
    use axum::http::{header::CONTENT_TYPE, StatusCode};

    #[test]
    fn compiled_view_into_response_returns_clean_utf8_html() {
        let view = CompiledView::new(WireTemplateId(1), &["<p>ok</p>"], 0, |mode| {
            if let EvalMode::Ssr(sink) = mode {
                if sink.should_emit_anchors() {
                    sink.buf.push_static("<!--kx:t-->");
                }
                sink.buf.push_static("<p>ok</p>");
            }
        });
        let resp = view.into_response();
        assert_eq!(resp.status(), StatusCode::OK);
        assert_eq!(
            resp.headers()
                .get(CONTENT_TYPE)
                .and_then(|v| v.to_str().ok()),
            Some("text/html; charset=utf-8")
        );
    }
}
