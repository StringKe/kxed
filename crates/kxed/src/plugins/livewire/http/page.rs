use super::super::{mount_error_response, runtime_error_response, session_cookie, viewer};
use crate::{AppCtx, Identity};
use axum::extract::OriginalUri;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::routing::get;
use axum::Router;
use kxed_livewire::{Layout, LivewireRuntime};
use std::sync::Arc;

pub(super) fn page_route(
    router: Router,
    endpoint: &str,
    path: String,
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
) -> Router {
    let route = path.clone();
    let endpoint = endpoint.to_string();
    router.route(
        &route,
        get(
            move |ctx: AppCtx, OriginalUri(uri): OriginalUri, headers: axum::http::HeaderMap| {
                let runtime = runtime.clone();
                let layout = layout.clone().endpoint(endpoint.clone());
                async move {
                    let identity = ctx.identity();
                    render_page(
                        runtime,
                        layout,
                        uri.path(),
                        uri.query(),
                        identity.as_deref(),
                        headers,
                    )
                    .await
                }
            },
        ),
    )
}

async fn render_page(
    runtime: Arc<LivewireRuntime>,
    layout: Layout,
    path: &str,
    query: Option<&str>,
    identity: Option<&Identity>,
    headers: axum::http::HeaderMap,
) -> axum::response::Response {
    match session_cookie::mount(runtime.as_ref(), path, query, viewer(identity), &headers).await {
        Ok(mounted) => match layout.document(path, &mounted).to_html() {
            Ok(html) => match runtime.check_document_html(&html) {
                Ok(()) => session_cookie::page_response(html, &mounted.session),
                Err(error) => {
                    let _ = runtime.drop_page(&mounted.page).await;
                    runtime_error_response(error)
                }
            },
            Err(error) => (StatusCode::INTERNAL_SERVER_ERROR, error.to_string()).into_response(),
        },
        Err(error) => mount_error_response(error),
    }
}
