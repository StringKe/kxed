//! 账户与认证全 12 页统一扩展体系：`AccountHook` + `AsyncAccountHookRegistry`（`join_all` 并发预渲染并按
//! `(weight, seq)` 与同步注册表归并）与 `AccountPageKind` + `AccountPageOutcome` + `OverrideHookMode`。

use futures_util::future::join_all;
use kxed_core::http::response::Response;
use kxed_livecell::fly::account::{AccountForm, AccountPage};
pub use kxed_livecell::hooks::{
    AccountHook, HookAccountPageKind as AccountPageKind, OverrideHookMode,
};
use kxed_livecell::hooks::{
    HookAmbient, HookScope, PreRenderedHook, RenderHookRegistration, RenderHookRegistry,
};
use kxed_livecell::{RenderSsr, RenderSsrExt, Viewer};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(in crate::livecell::fly) type AccountHookFuture =
    Pin<Box<dyn Future<Output = Option<(String, kxed_view::Assets)>> + Send>>;
pub(in crate::livecell::fly) type AccountPageFuture =
    Pin<Box<dyn Future<Output = AccountPageOutcome> + Send>>;

pub type AsyncAccountHookFn = Arc<dyn Fn(AccountPageCtx) -> AccountHookFuture + Send + Sync>;
pub(in crate::livecell::fly) type AccountPageOverrideFn =
    Arc<dyn Fn(AccountPageCtx, AccountPage) -> AccountPageFuture + Send + Sync>;

struct AccountPageCtxInner {
    base: Arc<str>,
    viewer: Option<Viewer>,
    locale: String,
    csrf: String,
    return_to: Option<String>,
}

/// 传给账户 Render Hook 与页面覆写回调的只读上下文（内部 `Arc` 共享，`clone` 零字符串分配）。
#[derive(Clone)]
pub struct AccountPageCtx(Arc<AccountPageCtxInner>);

impl AccountPageCtx {
    pub(crate) fn new(
        base: Arc<str>,
        viewer: Option<Viewer>,
        locale: impl Into<String>,
        csrf: impl Into<String>,
        return_to: Option<String>,
    ) -> Self {
        Self(Arc::new(AccountPageCtxInner {
            base,
            viewer,
            locale: locale.into(),
            csrf: csrf.into(),
            return_to,
        }))
    }

    /// 账户路由前缀（如 `/account`）。
    pub fn base(&self) -> &str {
        &self.0.base
    }

    /// 当前已登录访问者（登录/注册/2FA 挑战页为 `None`）。
    pub fn viewer(&self) -> Option<&Viewer> {
        self.0.viewer.as_ref()
    }

    /// 协商出的当前页面语言代码（如 `zh-CN`、`en`）。
    pub fn locale(&self) -> &str {
        &self.0.locale
    }

    /// 当前会话的表单 CSRF token。
    pub fn csrf(&self) -> &str {
        &self.0.csrf
    }

    /// 拼接账户路由前缀 `{base}/{segment}`。
    pub fn path(&self, segment: &str) -> String {
        let base = self.0.base.trim_end_matches('/');
        let seg = segment.trim_start_matches('/');
        if seg.is_empty() {
            base.to_owned()
        } else {
            format!("{base}/{seg}")
        }
    }

    /// 当前请求的 `return_to` 目标路径（若存在）。
    pub fn return_to(&self) -> Option<&str> {
        self.0.return_to.as_deref()
    }

    /// 异步钩子里画账户表单卡片，带本页的 CSRF 与语言；`key` 须在页面内唯一，规则同 `AccountForm::render_card_to`。
    pub fn form_card(
        &self,
        key: &str,
        form: AccountForm,
    ) -> impl RenderSsr + Send + 'static + use<> {
        form.into_card(key, self.csrf(), self.locale())
    }
}

/// 页面覆写回调的返回结果：既可复用/修改 `AccountPage`（继承默认外壳与导航），也可直接返回完整 HTTP `Response` 完全接管。
pub enum AccountPageOutcome {
    Page(Box<AccountPage>),
    Response(Response),
}

impl AccountPageOutcome {
    pub fn page(page: AccountPage) -> Self {
        Self::Page(Box::new(page))
    }

    pub fn response(response: Response) -> Self {
        Self::Response(response)
    }
}

#[derive(Clone)]
struct AsyncAccountHookEntry {
    slot: AccountHook,
    scope: HookScope,
    weight: i32,
    seq: u64,
    render: AsyncAccountHookFn,
}

/// 账户 SSR 页异步钩子注册表：按 `HookScope` 过滤并经 `join_all` 并发预渲染为 [`PreRenderedHook`]。
#[derive(Clone, Default)]
pub struct AsyncAccountHookRegistry {
    entries: Vec<AsyncAccountHookEntry>,
    next_seq: u64,
}

impl AsyncAccountHookRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn register<F, Fut, V>(
        &mut self,
        slot: AccountHook,
        scope: HookScope,
        weight: i32,
        renderer: F,
    ) -> &mut Self
    where
        F: Fn(AccountPageCtx) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Option<V>> + Send + 'static,
        V: RenderSsr + Send + 'static,
    {
        self.push_boxed(
            slot,
            scope,
            weight,
            Arc::new(move |ctx| {
                let fut = renderer(ctx);
                Box::pin(async move { fut.await.map(|view| view.render_with_assets()) })
            }),
        )
    }

    pub(in crate::livecell::fly) fn push_boxed(
        &mut self,
        slot: AccountHook,
        scope: HookScope,
        weight: i32,
        render: AsyncAccountHookFn,
    ) -> &mut Self {
        let seq = self.next_seq;
        self.next_seq = self.next_seq.saturating_add(1);
        self.entries.push(AsyncAccountHookEntry {
            slot,
            scope,
            weight,
            seq,
            render,
        });
        self
    }

    /// 并发执行命中当前 `ambient` 的全部异步钩子，产出的 [`PreRenderedHook`] 交给 `RenderHookRuntime` 与同步钩子归并排序。
    pub async fn pre_render(
        &self,
        ambient: &HookAmbient<'_>,
        ctx: &AccountPageCtx,
    ) -> Vec<PreRenderedHook> {
        let mut futures = Vec::new();
        let mut metas = Vec::new();
        for entry in &self.entries {
            if !entry.scope.matches(ambient) {
                continue;
            }
            metas.push((entry.slot, entry.weight, entry.seq));
            futures.push((entry.render)(ctx.clone()));
        }
        if futures.is_empty() {
            return Vec::new();
        }
        let results = join_all(futures).await;
        let mut rendered = Vec::with_capacity(results.len());
        for ((slot, weight, seq), maybe_rendered) in metas.into_iter().zip(results) {
            if let Some((html, assets)) = maybe_rendered {
                rendered.push(PreRenderedHook {
                    slot: slot.into(),
                    weight,
                    seq,
                    html,
                    assets,
                });
            }
        }
        rendered
    }
}

pub(in crate::livecell::fly) enum PreparedAccountPage {
    Page {
        page: Box<AccountPage>,
        pre_rendered: Vec<PreRenderedHook>,
        bypass_hooks: bool,
    },
    Response(Response),
}

#[derive(Clone, Default)]
pub(in crate::livecell::fly) struct AccountCustomizations {
    async_hooks: AsyncAccountHookRegistry,
    sync_hooks: RenderHookRegistry,
    overrides: Vec<(AccountPageKind, OverrideHookMode, AccountPageOverrideFn)>,
}

impl AccountCustomizations {
    pub(in crate::livecell::fly) fn push_async_hook(
        &mut self,
        slot: AccountHook,
        scope: HookScope,
        weight: i32,
        renderer: AsyncAccountHookFn,
    ) {
        self.async_hooks.push_boxed(slot, scope, weight, renderer);
    }

    pub(in crate::livecell::fly) fn push_sync_hook(
        &mut self,
        registration: RenderHookRegistration,
    ) {
        self.sync_hooks.add(registration);
    }

    pub(in crate::livecell::fly) fn extend_sync_hooks(&mut self, registry: &RenderHookRegistry) {
        self.sync_hooks.extend(registry);
    }

    pub(in crate::livecell::fly) fn sync_registry(&self) -> &RenderHookRegistry {
        &self.sync_hooks
    }

    pub(in crate::livecell::fly) fn set_override(
        &mut self,
        kind: AccountPageKind,
        mode: OverrideHookMode,
        handler: AccountPageOverrideFn,
    ) {
        if let Some((_, existing_mode, slot)) =
            self.overrides.iter_mut().find(|(k, _, _)| *k == kind)
        {
            *existing_mode = mode;
            *slot = handler;
        } else {
            self.overrides.push((kind, mode, handler));
        }
    }

    /// 先判定页面覆写：返回 `Response` 或 `OverrideHookMode::BypassHooks` 时完全跳过异步钩子；
    /// 否则并发预渲染异步钩子，连同页面交由渲染层与同步注册表按 `(weight, seq)` 归并。
    pub(in crate::livecell::fly) async fn prepare(
        &self,
        kind: AccountPageKind,
        route_path: &str,
        ctx: AccountPageCtx,
        mut page: AccountPage,
    ) -> PreparedAccountPage {
        if let Some((_, mode, handler)) = self.overrides.iter().find(|(k, _, _)| *k == kind) {
            match handler(ctx.clone(), page).await {
                AccountPageOutcome::Response(response) => {
                    return PreparedAccountPage::Response(response);
                }
                AccountPageOutcome::Page(overridden) => {
                    if *mode == OverrideHookMode::BypassHooks {
                        return PreparedAccountPage::Page {
                            page: overridden,
                            pre_rendered: Vec::new(),
                            bypass_hooks: true,
                        };
                    }
                    page = *overridden;
                }
            }
        }
        let ambient = HookAmbient::new()
            .with_account_page(kind)
            .with_route_path(route_path)
            .with_return_path(ctx.return_to());
        let pre_rendered = self.async_hooks.pre_render(&ambient, &ctx).await;
        PreparedAccountPage::Page {
            page: Box::new(page),
            pre_rendered,
            bypass_hooks: false,
        }
    }
}

pub(in crate::livecell::fly) fn account_route_path(base: &str, kind: AccountPageKind) -> String {
    let segment = match kind {
        AccountPageKind::Login => "login",
        AccountPageKind::Register => "register",
        AccountPageKind::Challenge => "challenge",
        AccountPageKind::Logout => "logout",
        AccountPageKind::TenantSwitch => "tenant",
        AccountPageKind::Impersonate => "impersonate",
        AccountPageKind::StopImpersonating => "stop-impersonating",
        AccountPageKind::TotpEnroll => "totp",
        AccountPageKind::PasswordSetup => "password/setup",
        AccountPageKind::TotpSetup => "totp/setup",
        AccountPageKind::Profile => "profile",
        AccountPageKind::Sessions => "sessions",
        AccountPageKind::Tokens => "tokens",
        AccountPageKind::Passkeys => "passkeys",
        _ => "",
    };
    let base = base.trim_end_matches('/');
    if segment.is_empty() {
        base.to_owned()
    } else {
        format!("{base}/{segment}")
    }
}
