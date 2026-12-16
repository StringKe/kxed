//! 顶栏末端：`Panel::topbar_item` 追加的条目与缺省账户菜单。持有会话 CSRF 令牌时「退出登录」直接提交 POST 表单一键退出，缺令牌时回退确认页链接；成员租户多于一个时另挂租户切换器。

use super::access::ErasedPanelAccess;
use super::hook_runtime::{wrap_shell_slot, RenderedFragment};
use super::{AccountLinks, PanelDefaults, ViewerTimezone};
use crate::hooks::ShellHook;
use crate::sdui::{
    Alert, ClosureCtx, Link, MessageArg, PostForm, RenderCtx, RenderSink, SchemaNode, SchemaRender,
    TenantChoice, TenantSwitcher, UserMenu, Viewer, ViewerProfile, ViewerTenant,
};
use kxed_utils::codec::encode_url_component;

/// 顶栏切换器最多列出的租户数，含当前租户；更多的租户经「查看全部」到账户页选择。
/// `PanelAccess::profile` 只需给出当前租户与另外至多这么多个，多出的一个说明还有更多。
pub const MENU_TENANT_LIMIT: usize = 5;

/// `Panel::topbar_item` 闭包的上下文：页面 viewer、mount 时取到的展示资料（与 `ctx.viewer_profile()` 同一份）与带查询串的本页地址。
pub struct TopbarCtx<'a> {
    pub(super) viewer: &'a Viewer,
    pub(super) profile: &'a ViewerProfile,
    pub(super) return_to: &'a str,
    pub(super) links: Option<&'a AccountLinks>,
    pub(super) api_tokens_url: Option<&'a str>,
    pub(super) defaults: &'a PanelDefaults,
    pub(super) timezone: &'a ViewerTimezone,
    pub(super) access: &'a dyn ErasedPanelAccess,
}

impl<'a> TopbarCtx<'a> {
    pub fn viewer(&self) -> &'a Viewer {
        self.viewer
    }

    pub fn profile(&self) -> &'a ViewerProfile {
        self.profile
    }

    pub fn defaults(&self) -> &'a PanelDefaults {
        self.defaults
    }

    pub fn timezone(&self) -> &'a ViewerTimezone {
        self.timezone
    }

    /// 本页地址，确认页的「返回」据此回到原页；自己的链接要带回原页时用它。
    pub fn return_to(&self) -> &'a str {
        self.return_to
    }

    pub fn account_links(&self) -> Option<&'a AccountLinks> {
        self.links
    }

    /// 缺省账户菜单的各个顶栏槽位：租户切换器（成员租户多于一个时）与用户菜单，链接都带回本页地址。
    /// `without_account_menu()` 之后自己在 `topbar_item` 里组合菜单时用它；没有账户地址或 viewer 未登录时为空。
    pub fn account_menu(&self, ctx: &RenderCtx<'_>) -> Vec<SchemaNode> {
        match self.links {
            Some(links) if self.viewer.is_authenticated() => {
                let fallback_tokens = self
                    .api_tokens_url
                    .is_none()
                    .then(|| self.access.account_tokens_url())
                    .flatten();
                links.menu(
                    ctx,
                    &self.labelled_profile(ctx),
                    self.return_to,
                    self.api_tokens_url,
                    fallback_tokens.as_deref(),
                    self.viewer.csrf_token(),
                )
            }
            _ => Vec::new(),
        }
    }

    /// 直接把缺省账户菜单的各个顶栏槽位渲染到 `sink`。
    pub fn render_account_menu(&self, ctx: &RenderCtx<'_>, sink: &mut RenderSink<'_>) {
        let closure_ctx = ClosureCtx::empty();
        for node in self.account_menu(ctx) {
            node.render(&closure_ctx, sink);
        }
    }

    /// 菜单头显示角色的称呼：`PanelAccess::role_label` 给了文案时按页面语言解析，没给时是存下的角色名。
    fn labelled_profile(&self, ctx: &RenderCtx<'_>) -> ViewerProfile {
        let mut profile = self.profile.clone();
        for role in &mut profile.roles {
            if let Some(label) = self.access.role_label(role) {
                *role = crate::fly::i18n::label(ctx, &label);
            }
        }
        profile
    }

    /// 模拟登录期间放在内容区最上方的横幅：写出正在以谁的身份操作，带「退出模拟」链到确认页；不在模拟或没有账户地址时返回 `false`。
    pub(super) fn render_impersonation_banner(
        &self,
        ctx: &RenderCtx<'_>,
        sink: &mut RenderSink<'_>,
    ) -> bool {
        let Some(links) = self.links.filter(|_| self.viewer.impersonator().is_some()) else {
            return false;
        };
        let name = self
            .profile
            .display_name
            .clone()
            .or_else(|| self.viewer.subject().map(str::to_owned))
            .unwrap_or_default();
        let back = encode_url_component(self.return_to);
        let stop = format!("{}?return_to={back}", links.stop_impersonating);
        let args = vec![("user", MessageArg::from(name))];
        let title = crate::fly::i18n::msg_with("fly-panel-impersonating", args);
        let exit = link("fly-account-stop-impersonating-title", stop).variant_default();
        sink.render(ctx.render(Alert::warning(title).banner().actions([exit])));
        true
    }
}

impl AccountLinks {
    fn menu(
        &self,
        ctx: &RenderCtx<'_>,
        profile: &ViewerProfile,
        return_to: &str,
        api_tokens_url: Option<&str>,
        account_tokens_url: Option<&str>,
        csrf_token: Option<&str>,
    ) -> Vec<SchemaNode> {
        let back = format!("return_to={}", encode_url_component(return_to));
        let mut slots = Vec::new();
        let mut menu = UserMenu::from_profile(profile)
            .key("fly-account")
            .align_end();
        if profile.menu_tenants.len() > 1 {
            let switcher = self.tenant_switcher(profile, &back);
            slots.push(
                RenderedFragment::capture(|sink| {
                    wrap_shell_slot(
                        ctx,
                        ShellHook::TenantMenuBefore,
                        ctx.render(switcher),
                        ShellHook::TenantMenuAfter,
                        sink,
                    );
                })
                .into_node(),
            );
        } else if let Some(tenant) = profile.current_tenant() {
            menu = menu.subtitle(tenant.name.clone());
        }
        menu = menu.link(link(
            "fly-account-title",
            format!("{}?{back}", self.profile),
        ));
        if !self.sessions.is_empty() {
            menu = menu.link(link(
                "fly-sessions-title",
                format!("{}?{back}", self.sessions),
            ));
        }
        if let Some(tokens_url) = api_tokens_url {
            menu = menu.link(Link::make(
                crate::fly::i18n::msg("fly-api-tokens-title"),
                tokens_url.to_owned(),
            ));
        } else if let Some(tokens_url) = account_tokens_url.filter(|url| !url.is_empty()) {
            menu = menu.link(link("fly-api-tokens-title", format!("{tokens_url}?{back}")));
        }
        let menu = menu.divider();
        let menu = match csrf_token.filter(|token| !token.is_empty()) {
            Some(csrf) => menu.post_form(
                PostForm::make(
                    crate::fly::i18n::msg("fly-account-sign-out"),
                    self.logout.clone(),
                )
                .csrf(csrf),
            ),
            None => menu.link(link(
                "fly-account-sign-out",
                format!("{}?{back}", self.logout),
            )),
        };
        slots.push(
            RenderedFragment::capture(|sink| {
                wrap_shell_slot(
                    ctx,
                    ShellHook::UserMenuBefore,
                    ctx.render(menu),
                    ShellHook::UserMenuAfter,
                    sink,
                );
            })
            .into_node(),
        );
        slots
    }

    /// 当前租户排在最前，其余按资料里的顺序取到上限为止；超出上限时末项链到账户页的完整租户列表。
    fn tenant_switcher(&self, profile: &ViewerProfile, back: &str) -> TenantSwitcher {
        let current = profile.menu_tenants.iter().filter(|tenant| tenant.current);
        let others = profile.menu_tenants.iter().filter(|tenant| !tenant.current);
        let shown = current
            .take(1)
            .chain(others)
            .take(MENU_TENANT_LIMIT)
            .map(choice);
        let confirm = self.tenant.clone();
        let back = back.to_string();
        let all = format!("{}?{back}", self.profile);
        let mut switcher = TenantSwitcher::make(shown)
            .key("fly-tenant")
            .heading(crate::fly::i18n::msg("fly-account-tenants"))
            .align_end()
            .external()
            .url_using(move |tenant| {
                let tenant = encode_url_component(tenant.id());
                format!("{confirm}?tenant={tenant}&{back}")
            });
        if profile.menu_tenants.len() > MENU_TENANT_LIMIT {
            switcher = switcher.more(link("fly-account-all-tenants", all));
        }
        switcher
    }
}

fn choice(tenant: &ViewerTenant) -> TenantChoice {
    TenantChoice::new(tenant.id.clone(), tenant.name.clone()).with_current(tenant.current)
}

fn link(label: &'static str, url: String) -> Link {
    Link::make(crate::fly::i18n::msg(label), url).external()
}
