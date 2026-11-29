//! Fly 列表的导出与导入路由：`with_panels` 回调里 `Panel::register` 交出带 `ExportAction` 或 `ImportAction` 的 Resource，这里把它们挂成 `{list}/export`（支持 `?format=csv|xlsx`）、`{list}/import`、`{list}/import/template` 与 `{list}/import/errors`。
//! 路由在主 router 上，`AuthPlugin` 与 `AuthorizationPlugin` 的路径规则照常裁决；权限、Panel 准入与租户核对在 Fly 里，这里只取身份、语言与请求体。

mod response;
mod upload;

use crate::livecell::{ctx_viewer, page_guard};
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection};
use crate::session::Session;
use axum::extract::{Form, OriginalUri, Path};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use kxed_core::command::CommandProcess;
use kxed_core::plugin::{PluginError, PluginResult, PluginRun};
use kxed_core::{AppCtx, Multipart};
use kxed_livecell::fly::resource::transfer::{TransferFormats, TransferRequest, TransferRoute};
use kxed_livecell::LivecellRuntime;
use response::{download_response, failed, page, scoped, ExportRecord};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use upload::{read_upload, Upload};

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
    let formats = resolve_formats(context);
    let router = routes
        .into_iter()
        .fold(Router::new(), |router, route| {
            let route = route.with_head(head.clone()).with_formats(formats.clone());
            mount(router, route, runtime.clone(), audit.clone())
        })
        .layer(csp);
    *slot
        .lock()
        .map_err(|_| "the Fly export route slot is poisoned")? = Some(router);
    Ok(value)
}

fn resolve_formats(context: &PluginRun) -> TransferFormats {
    if let Some(formats) = context.app_state().get::<TransferFormats>() {
        return (*formats).clone();
    }
    #[cfg(feature = "spreadsheet-xlsx")]
    {
        let config = context
            .app_state()
            .get::<crate::spreadsheet::SpreadsheetConfig>()
            .map(|cfg| (*cfg).clone())
            .unwrap_or_default();
        crate::spreadsheet::fly_transfer_formats(&config)
    }
    #[cfg(not(feature = "spreadsheet-xlsx"))]
    {
        TransferFormats::csv_only()
    }
}

pub(super) type TransferSlot = Arc<Mutex<Option<Router>>>;

/// `LivecellPlugin` 在 build 期按生效的 Layout（endpoint、本地覆盖与资产前缀）算出的 head 元素，导入页外壳据此加载脚本。
pub(crate) struct LayoutHead(pub(crate) Vec<kxed_livecell::HeadTag>);

type Params = Option<Path<BTreeMap<String, String>>>;

#[derive(Deserialize)]
struct ReceiptForm {
    csrf: String,
    format: String,
    receipt: String,
}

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
                    match runtime
                        .within_procedures(&viewer, route.export_formatted(request))
                        .await
                    {
                        Ok(download) => {
                            download_response(scoped(download, runtime, viewer, record))
                        }
                        Err(failure) => failed(failure),
                    }
                },
            ),
        );
    }
    if let Some(pattern) = route.import_pattern() {
        router = mount_import(router, route, runtime, &pattern);
    }
    router
}

fn mount_import(
    mut router: Router,
    route: Arc<TransferRoute>,
    runtime: Arc<LivecellRuntime>,
    pattern: &str,
) -> Router {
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
    let submit = {
        let (route, runtime) = (route.clone(), runtime.clone());
        move |ctx: AppCtx,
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
            match read_upload(body, &session).await {
                Ok(Upload::File { filename, bytes }) => page(
                    runtime
                        .within_procedures(
                            &viewer,
                            route.import_with_filename(request, filename, bytes),
                        )
                        .await,
                ),
                Ok(Upload::TooLarge) => failed(
                    runtime
                        .within_procedures(&viewer, route.import_too_large(request))
                        .await,
                ),
                Err(status) => status.into_response(),
            }
        }
    };
    router = crate::livecell::http::slash::canonical(
        router.route(pattern, get(form).post(submit)),
        pattern,
    );
    if let Some(template_pattern) = route.import_template_pattern() {
        let (route, runtime) = (route.clone(), runtime.clone());
        router = router.route(
            &template_pattern,
            get(
                move |ctx: AppCtx, uri: OriginalUri, headers: HeaderMap, params: Params| async move {
                    let request =
                        match request(&ctx, &runtime, &uri, &headers, None, params).await {
                            Ok(request) => request,
                            Err(response) => return *response,
                        };
                    let viewer = request.viewer.clone();
                    match runtime
                        .within_procedures(&viewer, route.import_template(request))
                        .await
                    {
                        Ok(download) => download_response(download),
                        Err(failure) => failed(failure),
                    }
                },
            ),
        );
    }
    if let Some(errors_pattern) = route.import_errors_pattern() {
        let (route, runtime) = (route.clone(), runtime.clone());
        router = router.route(
            &errors_pattern,
            post(
                move |ctx: AppCtx,
                      uri: OriginalUri,
                      headers: HeaderMap,
                      session: Session,
                      params: Params,
                      Form(form): Form<ReceiptForm>| async move {
                    let request =
                        match request(&ctx, &runtime, &uri, &headers, Some(&session), params).await
                        {
                            Ok(request) => request,
                            Err(response) => return *response,
                        };
                    if crate::session::verify_csrf(&session, &form.csrf)
                        .await
                        .is_err()
                    {
                        return StatusCode::FORBIDDEN.into_response();
                    }
                    let viewer = request.viewer.clone();
                    match runtime
                        .within_procedures(
                            &viewer,
                            route.import_error_receipt(request, form.format, form.receipt),
                        )
                        .await
                    {
                        Ok(download) => download_response(download),
                        Err(failure) => failed(failure),
                    }
                },
            ),
        );
    }
    router
}

/// 只有导入与回执路由带 session：表单提交要核对 CSRF 令牌，GET 下载不写 session。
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
