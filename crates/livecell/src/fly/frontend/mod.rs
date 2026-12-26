//! 自定义前端页面：应用提供静态产物（目录或内嵌字节）与页面上下文，kxed 在后台路由下带权限地出静态文件、上下文 JSON 与 CSRF 保护的 Procedure 调用桥。
//! 页面本身仍是 Fly 的一等页面（侧栏导航、登录跳转、403/503、Panel 外壳），正文用同源 iframe 承载前端应用。

use crate::fly::ResourceError;
use crate::sdui::{ComponentFuture, Language, PageLanguage, PreEscaped, RouteSkeleton, Viewer};
use serde_json::Value;
mod assets;
mod csp;
mod theme;

pub use assets::{FrontendAssets, FrontendFile};
pub use csp::FrontendCsp;
pub(crate) use theme::FrontendTheme;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::future::Future;
use std::sync::Arc;

/// 传给 [`FrontendPage::context`] 的请求事实：可信 viewer、绑定后的页面路由参数、查询串与协商出的界面语言。
pub struct FrontendCtx<'a> {
    pub viewer: &'a Viewer,
    pub params: &'a BTreeMap<String, String>,
    pub query: Option<&'a str>,
    pub language: &'a Language,
}

/// 交给 [`FrontendRoute::context`] 的一次上下文请求。
pub struct FrontendRequest {
    pub viewer: Viewer,
    pub params: BTreeMap<String, String>,
    pub query: Option<String>,
    pub language: Language,
}

/// 自定义前端页面契约：与 [`PageContract`](crate::fly::PageContract) 并列，声明路由、导航、权限与静态产物；
/// 页面由 Fly 外壳托管，正文经同源 iframe 加载应用提供的前端产物。
pub trait FrontendPage: Send + Sync + 'static {
    /// 相对 Panel 或 Cluster 前缀的路由路径（例如 `"editor"` 或 `"/workbench"`）。
    fn route() -> &'static str;

    /// 导航条目、页头与 `<title>` 的默认名称。
    fn localized_label(page: &impl PageLanguage) -> String;

    /// 侧栏导航图标；缺省不设，折叠侧栏时显示名称首字。
    fn icon() -> Option<PreEscaped<String>> {
        None
    }

    /// 静态默认副标题。
    fn description(_page: &impl PageLanguage) -> Option<String> {
        None
    }

    /// 跨页导航在途时的占位骨架形状。
    fn skeleton() -> Option<RouteSkeleton> {
        None
    }

    /// 是否在侧栏导航中展示入口。
    fn is_in_navigation() -> bool {
        true
    }

    /// 整屏页：iframe 铺满视口，侧栏、顶栏与页头都不显示，返回入口由前端应用自己提供。403/503 结果页仍带外壳。
    fn is_full_screen() -> bool {
        false
    }

    /// 页面级权限裁决：同时驱动侧栏可见性、页面 mount 403/503，以及静态文件、上下文与 Procedure 调用桥的准入。
    /// 返回 `Ok(true)` 放行、`Ok(false)` 拒绝，`Err` 为权限后端异常（可重试时回 503）。
    fn allows(&self, _viewer: &Viewer) -> impl Future<Output = Result<bool, ResourceError>> + Send {
        std::future::ready(Ok(true))
    }

    /// 动态页头主标题，默认取 [`Self::localized_label`]。
    fn heading(page: &impl PageLanguage) -> String {
        Self::localized_label(page)
    }

    /// 动态文档标题 `<title>`，默认取 [`Self::localized_label`]。
    fn document_title(page: &impl PageLanguage) -> String {
        Self::localized_label(page)
    }

    /// 动态副标题，默认取 [`Self::description`]。
    fn subheading(page: &impl PageLanguage) -> Option<String> {
        Self::description(page)
    }

    /// 前端产物来源（目录或内嵌字节）。
    fn assets(&self) -> FrontendAssets;

    /// 页面上下文里应用自定义的部分，返回任意 JSON 值；默认 `null`。`__context` 响应把它放在 `data` 字段。
    fn context(
        &self,
        _request: FrontendCtx<'_>,
    ) -> impl Future<Output = Result<Value, ResourceError>> + Send {
        std::future::ready(Ok(Value::Null))
    }

    /// 前端页面的 CSP，默认同源脚本、连接与预览 iframe，`frame-ancestors 'self'`。
    fn csp(&self) -> FrontendCsp {
        FrontendCsp::new()
    }
}

type AuthorizeFn = Arc<
    dyn Fn(
            Viewer,
            BTreeMap<String, String>,
        ) -> ComponentFuture<'static, Result<String, ResourceError>>
        + Send
        + Sync,
>;
type ContextFn = Arc<
    dyn Fn(FrontendRequest) -> ComponentFuture<'static, Result<Value, ResourceError>> + Send + Sync,
>;

/// host 挂载一条前端页面路由所需的全部事实：页面路由 pattern、准入闭包、上下文闭包、产物与 CSP。
pub struct FrontendRoute {
    page_pattern: String,
    authorize: AuthorizeFn,
    context: ContextFn,
    assets: FrontendAssets,
    theme: FrontendTheme,
    csp: String,
}

impl FrontendRoute {
    pub(crate) fn new(
        page_pattern: String,
        authorize: AuthorizeFn,
        context: ContextFn,
        assets: FrontendAssets,
        theme: FrontendTheme,
        csp: FrontendCsp,
    ) -> Self {
        Self {
            page_pattern,
            authorize,
            context,
            assets,
            theme,
            csp: csp.policy(),
        }
    }

    /// 页面路由 pattern，例如 `/t/{tenant}/editor/{id}`。
    pub fn page_pattern(&self) -> &str {
        &self.page_pattern
    }

    /// 读取 `{页面}/__frontend/` 下的一个文件：框架的 `__theme.css` 与 `__theme.js` 优先，其余按 [`FrontendAssets::spa_file`] 查找。
    pub fn file(&self, path: &str) -> Option<FrontendFile> {
        self.theme.file(path).or_else(|| self.assets.spa_file(path))
    }

    /// 前端页面与上下文、Procedure 响应使用的 CSP。
    pub fn csp(&self) -> &str {
        &self.csp
    }

    /// 从 host 路由参数里取出属于页面 pattern 的那部分，排除通配段。
    pub fn page_params(&self, raw: &BTreeMap<String, String>) -> BTreeMap<String, String> {
        let mut params = BTreeMap::new();
        for segment in self.page_pattern.split('/') {
            let Some(name) = segment
                .strip_prefix('{')
                .and_then(|name| name.strip_suffix('}'))
                .filter(|name| !name.starts_with('*'))
            else {
                continue;
            };
            if let Some(value) = raw.get(name) {
                params.insert(name.to_string(), value.clone());
            }
        }
        params
    }

    /// 检查 Panel 准入、租户与页面 `allows`；通过时返回绑定后的页面路径，作为上下文里的 `path`。
    pub fn admit(
        &self,
        viewer: &Viewer,
        params: &BTreeMap<String, String>,
    ) -> ComponentFuture<'static, Result<String, ResourceError>> {
        (self.authorize)(viewer.clone(), params.clone())
    }

    /// 计算应用自定义的上下文数据；调用前 host 已完成 [`Self::admit`]。
    pub fn context(
        &self,
        request: FrontendRequest,
    ) -> ComponentFuture<'static, Result<Value, ResourceError>> {
        (self.context)(request)
    }
}

thread_local! {
    static OFFERED: RefCell<Option<Vec<FrontendRoute>>> = const { RefCell::new(None) };
}

/// 在 `register` 期间同步收集 `Panel::register` 交出的前端页面路由；作用域之外注册的 Panel 没有 host 路由。
pub fn collect<T>(register: impl FnOnce() -> T) -> (T, Vec<FrontendRoute>) {
    let outer = OFFERED.with(|offered| offered.borrow_mut().replace(Vec::new()));
    let result = register();
    let routes = OFFERED.with(|offered| std::mem::replace(&mut *offered.borrow_mut(), outer));
    (result, routes.unwrap_or_default())
}

pub(crate) fn offer(route: FrontendRoute) -> bool {
    OFFERED.with(|offered| match offered.borrow_mut().as_mut() {
        Some(routes) => {
            routes.push(route);
            true
        }
        None => false,
    })
}
