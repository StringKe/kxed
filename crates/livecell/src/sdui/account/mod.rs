//! 账户域组件：全局搜索、用户菜单、租户切换器、简单页面壳与认证页面 Schema。组件只声明 UI 结构与校验规则；取数发生在 mount 与 event 里，凭据校验与会话建立由 handler 与 auth plugin 完成，组件树不执行 SQL。

pub mod auth;

mod assets;
pub(crate) mod dropdown;
mod menu;
mod native;
mod page;
mod profile;
mod search;
mod tenant;
#[cfg(test)]
mod tests;

pub use menu::UserMenu;
pub use native::{AccountForm, AccountInput, AccountPage};
pub use page::SimplePage;
pub use profile::DEFAULT_ACCOUNT_LABEL;
pub use search::{
    search_loader, GlobalSearch, GlobalSearchError, GlobalSearchSource, GlobalSearchState,
    SearchEvent, SearchLoader, SearchQuery, SearchResult, SearchStatus, DEFAULT_MIN_LENGTH,
    DEFAULT_SEARCH_DEBOUNCE, DEFAULT_SEARCH_LIMIT, KEY_TERM, SEARCH_FIELD_ROOT,
};
pub use tenant::{
    TenantChoice, TenantSubmit, TenantSwitcher, DEFAULT_TENANT_TEMPLATE, TENANT_PLACEHOLDER,
};

macro_rules! schema_account {
    ($($component:ty),+ $(,)?) => {$(
        impl crate::sdui::schema::SchemaComponent for $component {
            fn render_schema(&self, ctx: &crate::sdui::ClosureCtx<'_>) -> crate::sdui::Html {
                self.render_with_context(ctx)
            }
        }
    )+};
}

schema_account!(
    GlobalSearch,
    SimplePage,
    TenantSwitcher,
    UserMenu,
    auth::LoginForm,
    auth::TotpChallengeForm,
    auth::TotpDisableForm,
    auth::TotpSetupForm
);
