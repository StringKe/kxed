//! 自定义前端页面示例：`/t/{tenant}/workbench` 在后台外壳里用 iframe 加载内嵌的 `index.html` 与 `app.js`，
//! 前端从 `__frontend/__context` 取上下文，再带 CSRF 令牌经 `__frontend/__rpc/workbench.whoami` 用当前会话调用 procedure。
//! `/t/{tenant}/workbench/full` 用同一份产物演示整屏页；两页都引用框架提供的 `__theme.css` 与 `__theme.js`，颜色与深浅色跟随后台。

use crate::i18n::MESSAGES;
use kxed::plugins::livecell::fly::{FrontendAssets, FrontendCtx, FrontendPage, ResourceError};
use kxed::plugins::livecell::sdui::{PageLanguage, PreEscaped, Viewer};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};

const INDEX: &[u8] = include_bytes!("index.html");
const APP: &[u8] = include_bytes!("app.js");
const STYLE: &[u8] = include_bytes!("app.css");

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
        FrontendAssets::embedded([("index.html", INDEX), ("app.js", APP), ("app.css", STYLE)])
    }

    async fn context(&self, request: FrontendCtx<'_>) -> Result<Value, ResourceError> {
        Ok(json!({
            "greeting": MESSAGES.text(request.language, "workbench-greeting"),
            "open_full": MESSAGES.text(request.language, "workbench-open-full"),
            "leave_full": MESSAGES.text(request.language, "workbench-leave-full"),
        }))
    }
}

pub struct FullScreenWorkbench;

impl FrontendPage for FullScreenWorkbench {
    fn route() -> &'static str {
        "workbench/full"
    }

    fn localized_label(page: &impl PageLanguage) -> String {
        Workbench::localized_label(page)
    }

    fn is_in_navigation() -> bool {
        false
    }

    fn is_full_screen() -> bool {
        true
    }

    async fn allows(&self, viewer: &Viewer) -> Result<bool, ResourceError> {
        Workbench.allows(viewer).await
    }

    fn assets(&self) -> FrontendAssets {
        Workbench.assets()
    }

    async fn context(&self, request: FrontendCtx<'_>) -> Result<Value, ResourceError> {
        Workbench.context(request).await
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
