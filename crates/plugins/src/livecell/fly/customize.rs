//! 账户与认证全 7 页统一扩展体系：
//! - 第 1 层（[`AccountRenderHook`]）：标准插槽（Before/After），支持异步读取当前访问者动态渲染；
//! - 第 2 层（[`AccountPageKind`] + [`AccountPageOutcome`]）：页面级覆盖，既可基于默认 `AccountPage` 继承扩展，也可返回自定义 `Response` 完全接管。

use axum::response::Response;
use kxed_livecell::fly::account::AccountPage;
use kxed_livecell::{Html, Viewer};
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

pub(in crate::livecell::fly) type AccountHookFuture =
    Pin<Box<dyn Future<Output = Option<Html>> + Send>>;
pub(in crate::livecell::fly) type AccountPageFuture =
    Pin<Box<dyn Future<Output = AccountPageOutcome> + Send>>;

/// 账户与认证页的标准渲染 Hook 位置（全部 7 页 × Before/After）。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccountRenderHook {
    LoginFormBefore,
    LoginFormAfter,
    RegisterFormBefore,
    RegisterFormAfter,
    ChallengeFormBefore,
    ChallengeFormAfter,
    ProfileBefore,
    ProfileAfter,
    SessionsBefore,
    SessionsAfter,
    TokensBefore,
    TokensAfter,
    PasskeysBefore,
    PasskeysAfter,
}

/// 账户与认证内置 7 页标识，用于 [`super::FlyAccountPlugin::with_page_override`]。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccountPageKind {
    Login,
    Register,
    Challenge,
    Profile,
    Sessions,
    Tokens,
    Passkeys,
}

impl AccountPageKind {
    pub(crate) const fn hooks(self) -> (AccountRenderHook, AccountRenderHook) {
        match self {
            Self::Login => (
                AccountRenderHook::LoginFormBefore,
                AccountRenderHook::LoginFormAfter,
            ),
            Self::Register => (
                AccountRenderHook::RegisterFormBefore,
                AccountRenderHook::RegisterFormAfter,
            ),
            Self::Challenge => (
                AccountRenderHook::ChallengeFormBefore,
                AccountRenderHook::ChallengeFormAfter,
            ),
            Self::Profile => (
                AccountRenderHook::ProfileBefore,
                AccountRenderHook::ProfileAfter,
            ),
            Self::Sessions => (
                AccountRenderHook::SessionsBefore,
                AccountRenderHook::SessionsAfter,
            ),
            Self::Tokens => (
                AccountRenderHook::TokensBefore,
                AccountRenderHook::TokensAfter,
            ),
            Self::Passkeys => (
                AccountRenderHook::PasskeysBefore,
                AccountRenderHook::PasskeysAfter,
            ),
        }
    }
}

/// 传给账户 Render Hook 与页面覆写回调的只读上下文。
#[derive(Clone)]
pub struct AccountPageCtx {
    base: Arc<str>,
    viewer: Option<Viewer>,
    locale: String,
    csrf: String,
    return_to: Option<String>,
}

impl AccountPageCtx {
    pub(crate) fn new(
        base: Arc<str>,
        viewer: Option<Viewer>,
        locale: impl Into<String>,
        csrf: impl Into<String>,
        return_to: Option<String>,
    ) -> Self {
        Self {
            base,
            viewer,
            locale: locale.into(),
            csrf: csrf.into(),
            return_to,
        }
    }

    /// 当前已登录访问者（登录/注册/2FA 挑战页为 `None`）。
    pub fn viewer(&self) -> Option<&Viewer> {
        self.viewer.as_ref()
    }

    /// 协商出的当前页面语言代码（如 `zh-CN`、`en`）。
    pub fn locale(&self) -> &str {
        &self.locale
    }

    /// 当前会话的表单 CSRF token。
    pub fn csrf(&self) -> &str {
        &self.csrf
    }

    /// 拼接账户路由前缀 `{base}/{segment}`。
    pub fn path(&self, segment: &str) -> String {
        let base = self.base.trim_end_matches('/');
        let seg = segment.trim_start_matches('/');
        if seg.is_empty() {
            base.to_owned()
        } else {
            format!("{base}/{seg}")
        }
    }

    /// 当前请求的 `return_to` 目标路径（若存在）。
    pub fn return_to(&self) -> Option<&str> {
        self.return_to.as_deref()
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

pub(in crate::livecell::fly) type AccountRenderHookFn =
    Arc<dyn Fn(AccountPageCtx) -> AccountHookFuture + Send + Sync>;
pub(in crate::livecell::fly) type AccountPageOverrideFn =
    Arc<dyn Fn(AccountPageCtx, AccountPage) -> AccountPageFuture + Send + Sync>;

#[derive(Clone, Default)]
pub(in crate::livecell::fly) struct AccountCustomizations {
    hooks: Vec<(AccountRenderHook, AccountRenderHookFn)>,
    overrides: Vec<(AccountPageKind, AccountPageOverrideFn)>,
}

impl AccountCustomizations {
    pub(in crate::livecell::fly) fn push_hook(
        &mut self,
        hook: AccountRenderHook,
        renderer: AccountRenderHookFn,
    ) {
        self.hooks.push((hook, renderer));
    }

    pub(in crate::livecell::fly) fn set_override(
        &mut self,
        kind: AccountPageKind,
        handler: AccountPageOverrideFn,
    ) {
        if let Some((_, slot)) = self.overrides.iter_mut().find(|(k, _)| *k == kind) {
            *slot = handler;
        } else {
            self.overrides.push((kind, handler));
        }
    }

    /// 依次应用该页的 `Before`/`After` Render Hook，若注册了页面覆写则把已组合好的默认 `AccountPage` 交给覆写回调。
    pub(in crate::livecell::fly) async fn apply(
        &self,
        kind: AccountPageKind,
        ctx: AccountPageCtx,
        mut page: AccountPage,
    ) -> AccountPageOutcome {
        let (before_hook, after_hook) = kind.hooks();
        let mut before_items = Vec::new();
        for (registered, renderer) in &self.hooks {
            if *registered == before_hook {
                if let Some(html) = renderer(ctx.clone()).await {
                    before_items.push(html);
                }
            }
        }
        if !before_items.is_empty() {
            page = page.prepend_child(Html::fragment(before_items));
        }
        for (registered, renderer) in &self.hooks {
            if *registered == after_hook {
                if let Some(html) = renderer(ctx.clone()).await {
                    page = page.child(html);
                }
            }
        }
        if let Some((_, handler)) = self.overrides.iter().find(|(k, _)| *k == kind) {
            return handler(ctx, page).await;
        }
        AccountPageOutcome::page(page)
    }
}
