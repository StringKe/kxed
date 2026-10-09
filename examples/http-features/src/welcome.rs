use kxed::plugins::templates::{AppCtxTemplates, Rendered};
use kxed::prelude::*;

#[derive(Deserialize)]
pub(crate) struct WelcomeQuery {
    #[serde(default = "guest")]
    name: String,
}

fn guest() -> String {
    "guest".to_owned()
}

/// `.html` 模板自动做 HTML 转义，响应的 `Content-Type` 按同一模板名定为 `text/html`。
pub(crate) async fn welcome(
    ctx: AppCtx,
    Query(query): Query<WelcomeQuery>,
) -> Result<Rendered, AppErr> {
    ctx.render_template(
        "welcome.html",
        kxed::serde_json::json!({ "name": query.name, "rooms": super::greeting::ROOMS }),
    )
}
