//! 路由经 `router.api(routes!(..))` 登记，`OpenApiPlugin` 由 handler 上的 `#[utoipa::path]` 生成 `/openapi.json`，标题取 `config/openapi.toml`；
//! 这里只补 bearer 安全方案、全局安全要求与标签说明。WebSocket、业务 TCP 与 UDP 不属于 OpenAPI 描述范围。

use kxed::plugins::openapi::utoipa::openapi::security::{
    HttpAuthScheme, HttpBuilder, SecurityScheme,
};
use kxed::plugins::openapi::utoipa::{self, Modify, OpenApi};
use kxed::plugins::openapi::OpenApiPlugin;

pub(super) const PATH: &str = "/openapi.json";
const BEARER: &str = "operator_jwt";

#[derive(OpenApi)]
#[openapi(
    modifiers(&OperatorJwt),
    security(("operator_jwt" = [])),
    tags(
        (name = "service", description = "Banner and data source status"),
        (name = "events", description = "Events, push and broadcast"),
        (name = "tasks", description = "Task submission, status, results and cancellation"),
        (name = "cron", description = "Cron schedules and their runs"),
        (name = "residents", description = "Resident room state"),
        (name = "reports", description = "Paged reports with object-level authorization"),
        (name = "outbound", description = "Outbound HTTP to a third-party API"),
    ),
)]
struct ApiDoc;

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

pub(super) fn plugin() -> OpenApiPlugin {
    OpenApiPlugin::new().with_document(ApiDoc::openapi())
}
