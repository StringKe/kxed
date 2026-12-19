//! 自定义前端页面示例：`/t/{tenant}/workbench` 在后台外壳里用 iframe 加载内嵌的 `index.html` 与 `app.js`，
//! 前端从 `__frontend/__context` 取上下文，再带 CSRF 令牌经 `__frontend/__rpc/workbench.whoami` 用当前会话调用 procedure。

use crate::i18n::MESSAGES;
use kxed::plugins::livecell::fly::{FrontendAssets, FrontendCtx, FrontendPage, ResourceError};
use kxed::plugins::livecell::sdui::{PageLanguage, PreEscaped, Viewer};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};

const INDEX: &[u8] = include_bytes!("index.html");
const APP: &[u8] = include_bytes!("app.js");

pub struct Workbench;

impl FrontendPage for Workbench {
    fn route() -> &'static str {
        "workbench"
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        MESSAGES.text(page, "workbench")
    }

    fn icon() -> Option<PreEscaped<String>> {
        Some(crate::icons::svg("layout-dashboard"))
    }

    fn description(page: &impl PageLanguage) -> Option<String> {
        Some(MESSAGES.text(page, "workbench-description"))
    }

    async fn allows(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        Ok(viewer.tenant().is_some())
    }

    fn assets(&self) -> FrontendAssets {
        FrontendAssets::embedded([("index.html", INDEX), ("app.js", APP)])
    }

    async fn context(&self, request: FrontendCtx<'_>) -> Result<Value, ResourceError> {
        Ok(json!({"greeting": MESSAGES.text(request.language, "workbench-greeting")}))
    }
}

#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct WhoAmI {
    pub subject: String,
    pub tenant: Option<String>,
}

#[query(name = "workbench.whoami", role = ["admin", "member"])]
pub async fn whoami(ctx: &AppCtx) -> Result<WhoAmI, AppErr> {
    let identity = ctx.require_identity().await?;
    Ok(WhoAmI {
        subject: identity.subject().to_string(),
        tenant: identity.tenant().map(str::to_string),
    })
}
