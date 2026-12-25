//! 自定义前端页面的 HTTP 路由：在 `{page}/__frontend/` 下带权限地出静态产物、上下文 JSON 与 Procedure 调用桥。
//! 身份与登录跳转由主 router 上的 AuthPlugin 与 `session_redirect` 裁决；这里按当前 viewer 复核 Panel 准入、租户与页面 `allows`，写操作校验会话 CSRF。

mod reply;

use crate::livecell::locale;
use crate::livecell::page_guard;
use crate::livecell::viewer_grants::{attach_session_csrf, ctx_enriched_viewer};
use crate::session::{CSRF_HEADER, Session, csrf_token, verify_csrf};
use kxed_core::http::Router;
use kxed_core::http::body::Bytes;
use kxed_core::http::extract::{OriginalUri, Path};
use kxed_core::http::header::{CACHE_CONTROL, CONTENT_SECURITY_POLICY, CONTENT_TYPE};
use kxed_core::http::response::{IntoResponse, Redirect, Response};
use kxed_core::http::router::{get, post};
use kxed_core::http::{Extensions, HeaderMap, HeaderValue, StatusCode};
use kxed_core::{AppCtx, AppErr};
use kxed_livecell::fly::frontend::{FrontendRequest, FrontendRoute};
use kxed_livecell::{Language, LivecellRuntime, Viewer};
use kxed_web_site::attach_weak_etag;
use reply::{json_response, live_error_response, resource_error_response};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::Arc;

const ASSET_PARAM: &str = "__asset";
const PROCEDURE_PARAM: &str = "__procedure";

struct FrontendMount {
    route: Arc<FrontendRoute>,
    runtime: Arc<LivecellRuntime>,
    csp: HeaderValue,
}

type Params = Option<Path<BTreeMap<String, String>>>;

/// 把收集到的前端页面路由挂进 host router；每条路由的静态、上下文与 Procedure 入口都在页面地址的 `/__frontend/` 下。
pub(super) fn mount(
    router: Router,
    routes: Vec<FrontendRoute>,
    runtime: Arc<LivecellRuntime>,
) -> Router {
    routes.into_iter().fold(router, |router, route| {
        let csp = HeaderValue::from_str(route.csp()).unwrap_or_else(|_| {
            HeaderValue::from_static("default-src 'none'; frame-ancestors 'self'; base-uri 'none'")
        });
        let mount = Arc::new(FrontendMount {
            route: Arc::new(route),
            runtime: runtime.clone(),
            csp,
        });
        mount_route(router, mount)
    })
}

fn mount_route(mut router: Router, mount: Arc<FrontendMount>) -> Router {
    let base = format!(
        "{}/__frontend",
        mount.route.page_pattern().trim_end_matches('/')
    );
    let root = format!("{base}/");
    let context = format!("{base}/__context");
    let rpc = format!("{base}/__rpc/{{{PROCEDURE_PARAM}}}");
    let wildcard = format!("{base}/{{*{ASSET_PARAM}}}");
    router = router.route(
        &base,
        get(|OriginalUri(uri): OriginalUri| async move {
            let path = uri.path().trim_end_matches('/');
            let location = match uri.query() {
                Some(query) => format!("{path}/?{query}"),
                None => format!("{path}/"),
            };
            Redirect::permanent(&location)
        }),
    );
    {
        let mount = mount.clone();
        router = router.route(
            &root,
            get(
                move |ctx: AppCtx,
                      uri: OriginalUri,
                      headers: HeaderMap,
                      extensions: Extensions,
                      params: Params| {
                    let mount = mount.clone();
                    let incoming = Incoming::new(ctx, uri, headers, extensions, params);
                    async move { serve_asset(&mount, incoming, String::new()).await }
                },
            ),
        );
    }
    {
        let mount = mount.clone();
        router = router.route(
            &context,
            get(
                move |ctx: AppCtx,
                      uri: OriginalUri,
                      headers: HeaderMap,
                      extensions: Extensions,
                      session: Session,
                      params: Params| {
                    let mount = mount.clone();
                    let incoming = Incoming::new(ctx, uri, headers, extensions, params);
                    async move { serve_context(&mount, incoming, session).await }
                },
            ),
        );
    }
    {
        let mount = mount.clone();
        router = router.route(
            &rpc,
            post(
                move |ctx: AppCtx,
                      uri: OriginalUri,
                      headers: HeaderMap,
                      extensions: Extensions,
                      session: Session,
                      params: Params,
                      body: Bytes| {
                    let mount = mount.clone();
                    let incoming = Incoming::new(ctx, uri, headers, extensions, params);
                    async move { serve_rpc(&mount, incoming, session, body).await }
                },
            ),
        );
    }
    router.route(
        &wildcard,
        get(
            move |ctx: AppCtx,
                  uri: OriginalUri,
                  headers: HeaderMap,
                  extensions: Extensions,
                  params: Params| {
                let mount = mount.clone();
                let incoming = Incoming::new(ctx, uri, headers, extensions, params);
                async move {
                    let asset = incoming.raw.get(ASSET_PARAM).cloned().unwrap_or_default();
                    serve_asset(&mount, incoming, asset).await
                }
            },
        ),
    )
}

struct Incoming {
    ctx: AppCtx,
    uri: OriginalUri,
    headers: HeaderMap,
    extensions: Extensions,
    raw: BTreeMap<String, String>,
}

impl Incoming {
    fn new(
        ctx: AppCtx,
        uri: OriginalUri,
        headers: HeaderMap,
        extensions: Extensions,
        params: Params,
    ) -> Self {
        Self {
            ctx,
            uri,
            headers,
            extensions,
            raw: params.map(|Path(map)| map).unwrap_or_default(),
        }
    }
}

struct Admitted {
    viewer: Viewer,
    language: Language,
    params: BTreeMap<String, String>,
    page_path: String,
    query: Option<String>,
}

async fn admit(mount: &FrontendMount, incoming: &Incoming) -> Result<Admitted, Box<Response>> {
    let refused = |response: Response| Box::new(response);
    let Incoming {
        ctx,
        uri,
        headers,
        extensions,
        raw,
    } = incoming;
    let guard =
        page_guard(&ctx.app_state(), uri.path()).map_err(|error| refused(error.into_response()))?;
    let viewer = ctx_enriched_viewer(ctx, guard.as_deref(), headers)
        .await
        .map_err(|error| refused(error.into_response()))?;
    let viewer = attach_session_csrf(viewer, extensions).await;
    let language = mount
        .runtime
        .language(locale::negotiate(&mount.runtime, headers));
    let params = mount.route.page_params(raw);
    let page_path = mount
        .route
        .admit(&viewer, &params)
        .await
        .map_err(|error| refused(resource_error_response(error, &language)))?;
    Ok(Admitted {
        viewer,
        language,
        params,
        page_path,
        query: uri.query().map(str::to_owned),
    })
}

async fn serve_asset(mount: &FrontendMount, incoming: Incoming, asset_path: String) -> Response {
    if let Err(response) = admit(mount, &incoming).await {
        return *response;
    }
    let assets = mount.route.assets().clone();
    let file = match tokio::task::spawn_blocking(move || assets.spa_file(&asset_path)).await {
        Ok(file) => file,
        Err(_) => return AppErr::internal("The frontend asset reader failed.").into_response(),
    };
    let Some(file) = file else {
        return AppErr::new(StatusCode::NOT_FOUND, "The file does not exist.")
            .with_code("fly_asset_not_found")
            .into_response();
    };
    let bytes = Bytes::from(file.bytes.into_owned());
    let mut response = Response::new(kxed_core::http::body::Body::from(bytes.clone()));
    attach_weak_etag(&mut response, &bytes);
    let response_headers = response.headers_mut();
    response_headers.insert(CONTENT_TYPE, HeaderValue::from_static(file.content_type));
    // 文件名不带内容哈希，换版后地址不变：每次使用前都要向服务端核对。
    response_headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    response_headers.insert(CONTENT_SECURITY_POLICY, mount.csp.clone());
    response_headers.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    response
}

async fn serve_context(mount: &FrontendMount, incoming: Incoming, session: Session) -> Response {
    let admitted = match admit(mount, &incoming).await {
        Ok(admitted) => admitted,
        Err(response) => return *response,
    };
    let csrf = match csrf_token(&session).await {
        Ok(token) => token,
        Err(error) => return AppErr::from(error).into_response(),
    };
    let route = &mount.route;
    let data = match route
        .context(FrontendRequest {
            viewer: admitted.viewer.clone(),
            params: admitted.params.clone(),
            query: admitted.query.clone(),
            language: admitted.language.clone(),
        })
        .await
    {
        Ok(data) => data,
        Err(error) => return resource_error_response(error, &admitted.language),
    };
    let payload = json!({
        "path": admitted.page_path,
        "pattern": route.page_pattern(),
        "params": admitted.params,
        "query": admitted.query,
        "locale": admitted.language.locale().as_str(),
        "viewer": {
            "authenticated": admitted.viewer.is_authenticated(),
            "subject": admitted.viewer.subject(),
            "tenant": admitted.viewer.tenant(),
            "guard": admitted.viewer.guard(),
        },
        "csrf_token": csrf,
        "data": data,
    });
    json_response(mount, StatusCode::OK, &payload)
}

async fn serve_rpc(
    mount: &FrontendMount,
    incoming: Incoming,
    session: Session,
    body: Bytes,
) -> Response {
    let procedure = incoming
        .raw
        .get(PROCEDURE_PARAM)
        .cloned()
        .unwrap_or_default();
    let admitted = match admit(mount, &incoming).await {
        Ok(admitted) => admitted,
        Err(response) => return *response,
    };
    let submitted = incoming
        .headers
        .get(CSRF_HEADER)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("");
    if let Err(error) = verify_csrf(&session, submitted).await {
        return AppErr::from(error).into_response();
    }
    let input: Value = if body.is_empty() {
        json!({})
    } else {
        match serde_json::from_slice(&body) {
            Ok(value) => value,
            Err(_) => {
                return AppErr::bad_request("The request body must be valid JSON.")
                    .with_code("invalid_json")
                    .into_response();
            }
        }
    };
    let Some(runner) = mount.runtime.procedure_runner() else {
        return AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "The operation is temporarily unavailable.",
        )
        .with_code("fly_frontend_unavailable")
        .into_response();
    };
    let result = mount
        .runtime
        .within_procedures(
            &admitted.viewer,
            runner.call(&admitted.viewer, &procedure, input),
        )
        .await;
    match result {
        Ok(value) => json_response(mount, StatusCode::OK, &value),
        Err(error) => live_error_response(error),
    }
}
