//! Fly 列表的导出与导入路由：`with_panels` 回调里 `Panel::register` 交出带 `ExportAction` 或 `ImportAction` 的 Resource，这里把它们挂成 `{list}/export`（GET，流式 CSV）与 `{list}/import`（GET 表单、POST multipart）。
//! 路由在主 router 上，`AuthPlugin` 与 `AuthorizationPlugin` 的路径规则照常裁决；权限、Panel 准入与租户核对在 Fly 里，这里只取身份、语言与请求体。

use crate::livecell::{ctx_viewer, page_guard};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::session::Session;
use axum::body::Body;
use axum::extract::{OriginalUri, Path};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use axum::Router;
use futures_util::StreamExt;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::{AppCtx, AppErr, FileRule, FormPart, Multipart};
use kxed_livecell::fly::resource::transfer::{
    sheet::MAX_IMPORT_BYTES, CsvDownload, TransferFailure, TransferRequest, TransferRoute,
};
use kxed_livecell::{LivecellRuntime, Viewer};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// 账户路由的 transform 在全部 plugin start 之后才执行，导出与导入路由放进 `slot` 随它并入主 router；一个 plugin 在同一 stage 只能登记一次 transform。回调失败时不挂任何路由。
pub(super) async fn collect<T>(
    context: &PluginRun,
    slot: &TransferSlot,
    audit: Option<DatabaseConnection>,
    register: impl FnOnce() -> PluginResult<T>,
) -> PluginResult<T> {
    let (result, routes) = kxed_livecell::fly::resource::transfer::collect(register);
    let value = result?;
    if routes.is_empty() {
        return Ok(value);
    }
    let exports = routes.iter().any(|route| route.export_pattern().is_some());
    if let Some(db) = audit.as_ref().filter(|_| exports) {
        if !CommandProcess::is_active(&context.app_state()) {
            let probe = db.execute_unprepared("SELECT 1 FROM kxed_audit_log WHERE 1 = 0");
            probe.await.map_err(|_| PluginError::config("FlyDatabaseAccountPlugin::with_export_audit needs the kxed_audit_log table: put audit::history_migrations() first in the application Migrator"))?;
        }
    }
    let runtime = context
        .app_state()
        .get::<LivecellRuntime>()
        .ok_or("Fly export and import need LivecellPlugin registered before FlyAccountPlugin")?;
    let csp = crate::livecell::hardening::csp_layer(
        &*context.config::<crate::livecell::LivecellConfig>()?,
    )?;
    let head = context
        .app_state()
        .get::<LayoutHead>()
        .ok_or("Fly export and import need LivecellPlugin registered before FlyAccountPlugin")?
        .0
        .clone();
    let router = routes
        .into_iter()
        .fold(Router::new(), |router, route| {
            let route = route.with_head(head.clone());
            mount(router, route, runtime.clone(), audit.clone())
        })
        .layer(csp);
    *slot
        .lock()
        .map_err(|_| "the Fly export route slot is poisoned")? = Some(router);
    Ok(value)
}

pub(super) type TransferSlot = Arc<Mutex<Option<Router>>>;

/// `LivecellPlugin` 在 build 期按生效的 Layout（endpoint、本地覆盖与资产前缀）算出的 head 元素，导入页外壳据此加载脚本。
pub(crate) struct LayoutHead(pub(crate) Vec<kxed_livecell::HeadTag>);

type Params = Option<Path<BTreeMap<String, String>>>;

fn mount(
    mut router: Router,
    route: TransferRoute,
    runtime: Arc<LivecellRuntime>,
    audit: Option<DatabaseConnection>,
) -> Router {
    let route = Arc::new(route);
    if let Some(pattern) = route.export_pattern() {
        let (route, runtime) = (route.clone(), runtime.clone());
        router = crate::livecell::http::slash::canonical(router, &pattern);
        router = router.route(
            &pattern,
            get(
                move |ctx: AppCtx, uri: OriginalUri, headers: HeaderMap, params: Params| async move {
                    let request =
                        match request(&ctx, &runtime, &uri, &headers, None, params).await {
                            Ok(request) => request,
                            Err(response) => return *response,
                        };
                    let viewer = request.viewer.clone();
                    let record = audit.map(|db| ExportRecord {
                        db,
                        query: request.query.clone(),
                    });
                    match runtime.within_procedures(&viewer, route.export(request)).await {
                        Ok(download) => csv(scoped(download, runtime, viewer, record)),
                        Err(failure) => failed(failure),
                    }
                },
            ),
        );
    }
    if let Some(pattern) = route.import_pattern() {
        let form = {
            let (route, runtime) = (route.clone(), runtime.clone());
            move |ctx: AppCtx,
                  uri: OriginalUri,
                  headers: HeaderMap,
                  session: Session,
                  params: Params| async move {
                let request =
                    match request(&ctx, &runtime, &uri, &headers, Some(&session), params).await {
                        Ok(request) => request,
                        Err(response) => return *response,
                    };
                let viewer = request.viewer.clone();
                page(
                    runtime
                        .within_procedures(&viewer, route.import_page(request))
                        .await,
                )
            }
        };
        let submit = move |ctx: AppCtx,
                           uri: OriginalUri,
                           headers: HeaderMap,
                           session: Session,
                           params: Params,
                           body: Multipart| async move {
            let request =
                match request(&ctx, &runtime, &uri, &headers, Some(&session), params).await {
                    Ok(request) => request,
                    Err(response) => return *response,
                };
            let viewer = request.viewer.clone();
            match upload(body, &session).await {
                Ok(Upload::File(bytes)) => page(
                    runtime
                        .within_procedures(&viewer, route.import(request, bytes))
                        .await,
                ),
                Ok(Upload::TooLarge) => failed(
                    runtime
                        .within_procedures(&viewer, route.import_too_large(request))
                        .await,
                ),
                Err(status) => status.into_response(),
            }
        };
        router = crate::livecell::http::slash::canonical(
            router.route(&pattern, get(form).post(submit)),
            &pattern,
        );
    }
    router
}

/// 响应体在 handler 返回之后才逐页取数，每次取数都要重新进入 procedure 作用域，槽位里的 `list` 才取得到本页身份。
/// 开了审计时最后一块发出之后写一条 `fly_export` 记录，写不进时以错误结尾，浏览器把下载标成失败。
fn scoped(
    download: CsvDownload,
    runtime: Arc<LivecellRuntime>,
    viewer: Viewer,
    record: Option<ExportRecord>,
) -> CsvDownload {
    let CsvDownload { filename, body } = download;
    let record = record.map(|record| (record, filename.trim_end_matches(".csv").to_owned()));
    let body = futures_util::stream::unfold(
        (body, runtime, viewer, record, false),
        |(mut body, runtime, viewer, mut record, failed)| async move {
            if failed {
                return None;
            }
            let item = match runtime.within_procedures(&viewer, body.next()).await {
                Some(item) => item,
                None => {
                    let (record, resource) = record.take()?;
                    let written = record.write(&resource, &viewer);
                    Err(runtime.within_procedures(&viewer, written).await.err()?)
                }
            };
            let failed = item.is_err();
            Some((item, (body, runtime, viewer, record, failed)))
        },
    )
    .boxed();
    CsvDownload { filename, body }
}

/// 导出审计记录写进 `SeaOrmPlugin` 的库；`query` 是这次下载的列表查询串。
#[derive(Clone)]
pub(super) struct ExportRecord {
    db: DatabaseConnection,
    query: Option<String>,
}

impl ExportRecord {
    async fn write(self, resource: &str, viewer: &Viewer) -> Result<(), String> {
        let payload = json!({"resource": resource, "tenant": viewer.tenant(), "query": self.query});
        let written = crate::seaorm::audit::record(&self.db, "fly_export", "export", payload);
        written.await.map_err(|error| {
            let cause = crate::seaorm::ErrorCause::of(&error);
            tracing::error!(target: "kxed::livecell", kind = cause.kind, code = cause.code.as_deref(), "Fly export audit record failed; the download ends with an error");
            "the export could not be recorded".to_owned()
        })
    }
}

/// 只有导入的两条路由带 session：导入表单要 CSRF 令牌，下载不写 session。
async fn request(
    ctx: &AppCtx,
    runtime: &LivecellRuntime,
    uri: &OriginalUri,
    headers: &HeaderMap,
    session: Option<&Session>,
    params: Params,
) -> Result<TransferRequest, Box<Response>> {
    let refused = |response: Response| Box::new(response);
    let guard = page_guard(&ctx.app_state(), uri.path())
        .map_err(|status| refused(status.into_response()))?;
    let viewer =
        ctx_viewer(ctx, guard.as_deref()).map_err(|error| refused(error.into_response()))?;
    let csrf = match session {
        Some(session) => crate::session::csrf_token(session)
            .await
            .map_err(|_| refused(StatusCode::SERVICE_UNAVAILABLE.into_response()))?,
        None => String::new(),
    };
    Ok(TransferRequest {
        viewer,
        params: params.map(|Path(params)| params).unwrap_or_default(),
        query: uri.query().map(str::to_owned),
        language: runtime.language(crate::livecell::locale::negotiate(runtime, headers)),
        csrf,
    })
}

enum Upload {
    File(Vec<u8>),
    /// 请求体在文件读完前超过了 `server.http.max_body_bytes`。
    TooLarge,
}

/// 读到文件之前先核对表单里排在前面的 session CSRF 令牌。文件最多读到上限多一个字节就停，超限由 Fly 按同一个上限判定并给出结果页，剩下的请求体不再读。
async fn upload(mut form: Multipart, session: &Session) -> Result<Upload, StatusCode> {
    let rule = FileRule::new()
        .max_fields(4)
        .field("csrf", FileRule::new().max_bytes(256));
    let mut verified = false;
    // multipart 解析会先读进已到达的请求体，超限可能发生在 CSRF 字段交出之前；结果页不写入任何数据，因此不以核对过 CSRF 为前提。
    // 中途断连同样是 `invalid_body`（客户端已收不到响应）；准入层只在确实超限时保留 handler 的 413，超时与预算耗尽改写成自己的状态码。
    let read_failed = |error: AppErr| match error.code() {
        Some("invalid_body") => Ok(Upload::TooLarge),
        _ => Err(error.status()),
    };
    loop {
        let part = match form.next_part(&rule).await {
            Ok(Some(part)) => part,
            Ok(None) => break,
            Err(error) => return read_failed(error),
        };
        match part {
            FormPart::Text { name, value } if name == "csrf" => {
                crate::session::verify_csrf(session, &value)
                    .await
                    .map_err(|_| StatusCode::FORBIDDEN)?;
                verified = true;
            }
            FormPart::File(_) if !verified => return Err(StatusCode::FORBIDDEN),
            FormPart::File(mut file) if file.name() == "file" => {
                let mut bytes = Vec::new();
                loop {
                    match file.chunk().await {
                        Ok(Some(chunk)) => bytes.extend_from_slice(&chunk),
                        Ok(None) => break,
                        Err(error) => return read_failed(error),
                    }
                    if bytes.len() > MAX_IMPORT_BYTES {
                        bytes.truncate(MAX_IMPORT_BYTES + 1);
                        break;
                    }
                }
                return Ok(Upload::File(bytes));
            }
            _ => {}
        }
    }
    Err(StatusCode::BAD_REQUEST)
}

fn csv(download: kxed_livecell::fly::resource::transfer::CsvDownload) -> Response {
    let disposition = format!("attachment; filename=\"{}\"", download.filename);
    let mut response = Response::new(Body::from_stream(download.body));
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/csv; charset=utf-8"),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        headers.insert(header::CONTENT_DISPOSITION, value);
    }
    super::http::protected(response)
}

fn page(result: Result<String, TransferFailure>) -> Response {
    match result {
        Ok(document) => super::http::protected(Html(document).into_response()),
        Err(failure) => failed(failure),
    }
}

fn failed(failure: TransferFailure) -> Response {
    let status = StatusCode::from_u16(failure.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
    let mut response = super::http::protected(Html(failure.document).into_response());
    *response.status_mut() = status;
    response
}
