//! `/openapi.json` 由 handler 上的 `#[utoipa::path]` 生成，经 `App::axum_router` 挂载；WebSocket、业务 TCP 与 UDP 不属于 OpenAPI 描述范围。

use kxed::axum::routing::get;
use kxed::axum::Router;
use kxed::prelude::Json;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

pub(super) const PATH: &str = "/openapi.json";
const BEARER: &str = "operator_jwt";

#[derive(OpenApi)]
#[openapi(
    info(title = "kxed full backend", description = "HTTP surface of the kxed full-backend example"),
    paths(
        super::index,
        super::emit_audit,
        super::ledger::audit_deliveries,
        super::push_to_user,
        super::broadcast_to_topic,
        super::compute::compute_report,
        super::jobs::dispatch_report,
        super::tasks_api::submit_sleep,
        super::tasks_api::task_status,
        super::tasks_api::task_result,
        super::tasks_api::cancel_task,
        super::cron_api::create_tick_schedule,
        super::cron_api::cancel_schedule,
        super::ledger::cron_runs,
        super::rooms::snapshot,
        super::rooms::score,
        super::resources::status,
        super::reports::list,
        super::reports::show,
        super::rates::usd_rate,
    ),
    modifiers(&OperatorJwt),
    security(("operator_jwt" = [])),
)]
pub(super) struct ApiDoc;

struct OperatorJwt;

impl Modify for OperatorJwt {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let scheme = HttpBuilder::new()
            .scheme(HttpAuthScheme::Bearer)
            .bearer_format("JWT")
            .description(Some("HS256 JWT signed with auth.jwt.secret; side-effect routes require the role=operator claim"))
            .build();
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(BEARER, SecurityScheme::Http(scheme));
    }
}

pub(super) fn router() -> Router {
    let document = ApiDoc::openapi();
    Router::new().route(PATH, get(move || async move { Json(document) }))
}
