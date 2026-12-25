use crate::RequestContext;
use crate::http::Router;
use crate::http::body::{Body, BoxError, Request, Response};
use crate::http::extract::State;
use crate::http::middleware::{Next, from_fn_with_state};
use bytes::Bytes;
use http_body::Body as HttpBody;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::task::{Context, Poll};

#[derive(Clone)]
struct HarnessRequestState {
    app: crate::plugin::AppState,
    next_request_id: Arc<AtomicU64>,
}

impl HarnessRequestState {
    fn new(app: crate::plugin::AppState) -> Self {
        Self {
            app,
            next_request_id: Arc::new(AtomicU64::new(1)),
        }
    }
}

pub(super) fn install_request_context(
    app: crate::plugin::AppState,
    http: Router,
    websocket: Option<Router>,
) -> (Router, Option<Router>) {
    let state = HarnessRequestState::new(app);
    let layer = from_fn_with_state(state, request_context);
    (
        http.layer(layer.clone()),
        websocket.map(|router| router.layer(layer)),
    )
}

async fn request_context(
    State(state): State<HarnessRequestState>,
    mut request: Request,
    next: Next,
) -> Response {
    let context = match request.extensions().get::<RequestContext>() {
        Some(context) => context.clone(),
        None => {
            let id = state.next_request_id.fetch_add(1, Ordering::Relaxed);
            let context = RequestContext::new(format!("plugin-harness-{id}"), state.app);
            request.extensions_mut().insert(context.clone());
            context
        }
    };
    let response = crate::audit::within_request(context.clone(), next.run(request)).await;
    response.map(|inner| Body::new(RequestScopedBody { inner, context }))
}

/// 与 facade 的响应体一致：handler 返回后才被 poll 的流式 body 仍在请求 actor 作用域内。
struct RequestScopedBody {
    inner: Body,
    context: RequestContext,
}

impl HttpBody for RequestScopedBody {
    type Data = Bytes;
    type Error = BoxError;

    fn poll_frame(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Option<Result<http_body::Frame<Self::Data>, Self::Error>>> {
        let this = self.get_mut();
        let inner = &mut this.inner;
        crate::audit::poll_within_request(&this.context, || Pin::new(inner).poll_frame(cx))
    }

    fn is_end_stream(&self) -> bool {
        self.inner.is_end_stream()
    }

    fn size_hint(&self) -> http_body::SizeHint {
        self.inner.size_hint()
    }
}
