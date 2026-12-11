use crate::hooks::{
    AccountHook, HookAccountPageKind, HookAmbient, HookScope, PageHook, RenderHookRegistration,
    RenderHookRegistry, RenderHookRuntime, ShellHook,
};
use crate::sdui::{
    AccountForm, AccountInput, AccountPage, Html, RenderCtx, SchemaRender, UserMenu,
};
use crate::Layout;

#[test]
fn single_account_page_fires_simple_page_and_main_form_hooks_in_order() {
    let mut registry = RenderHookRegistry::new();
    let scope = HookScope::AccountPage(HookAccountPageKind::Login);
    registry.add(RenderHookRegistration::html(
        PageHook::SimplePageStart,
        |_| Html::text("[simple-start]"),
    ));
    registry.add(RenderHookRegistration::html(
        PageHook::SimplePageEnd,
        |_| Html::text("[simple-end]"),
    ));
    registry.add(
        RenderHookRegistration::html(AccountHook::PageBefore, |_| Html::text("[page-before]"))
            .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::PageAfter, |_| Html::text("[page-after]"))
            .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::FormBefore, |_| Html::text("[form-before]"))
            .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::FormAfter, |_| Html::text("[form-after]"))
            .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::FormActionsBefore, |_| {
            Html::text("[act-before]")
        })
        .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::html(AccountHook::FormActionsAfter, |_| Html::text("[act-after]"))
            .scope(scope),
    );

    let ambient = HookAmbient::new().with_account_page(HookAccountPageKind::Login);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let page = AccountPage::new("Sign in")
        .form(
            AccountForm::new("/account/login", "Sign in")
                .primary()
                .as_main_form()
                .input(AccountInput::text("username", "Username", "")),
        )
        .child(Html::text("[register-link]"));

    let html = page.document_with_ctx(&Layout::new(), "csrf-1", true, &ctx, "/account");

    let s_start = html.find("[simple-start]").expect("SimplePageStart");
    let p_before = html.find("[page-before]").expect("PageBefore");
    let f_before = html.find("[form-before]").expect("FormBefore");
    let form_open = html.find("<form ").expect("form open");
    let a_before = html.find("[act-before]").expect("FormActionsBefore");
    let submit = form_open
        + html[form_open..]
            .find("type=\"submit\"")
            .expect("submit btn");
    let a_after = html.find("[act-after]").expect("FormActionsAfter");
    let form_close = html.find("</form>").expect("form close");
    let f_after = html.find("[form-after]").expect("FormAfter");
    let reg_link = html.find("[register-link]").expect("register link");
    let p_after = html.find("[page-after]").expect("PageAfter");
    let s_end = html.find("[simple-end]").expect("SimplePageEnd");

    assert!(s_start < p_before && p_before < f_before && f_before < form_open);
    assert!(form_open < a_before && a_before < submit && submit < a_after && a_after < form_close);
    assert!(form_close < f_after && f_after < reg_link && reg_link < p_after && p_after < s_end);
}

#[test]
fn workspace_renders_after_cards_outside_cards_and_skips_form_hooks_on_non_main_forms() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        AccountHook::PageBefore,
        |_| Html::text("[ws-page-before]"),
    ));
    registry.add(RenderHookRegistration::html(AccountHook::PageAfter, |_| {
        Html::text("[ws-page-after]")
    }));
    registry.add(RenderHookRegistration::html(
        AccountHook::WorkspaceNavBefore,
        |_| Html::text("[ws-nav-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        AccountHook::WorkspaceNavAfter,
        |_| Html::text("[ws-nav-after]"),
    ));
    registry.add(RenderHookRegistration::html(
        AccountHook::FormBefore,
        |_| Html::text("[should-not-fire-on-card-form]"),
    ));

    let ambient = HookAmbient::new().with_account_page(HookAccountPageKind::Profile);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);

    // 工作区多张卡片表单（即使带 .primary() 样式）不调用 .as_main_form()，绝不触发 FormBefore
    let page = AccountPage::new("Profile")
        .workspace("/admin", "Back")
        .form(
            AccountForm::new("/account/profile", "Save")
                .primary()
                .heading("Card 1"),
        )
        .form(
            AccountForm::new("/account/password", "Update")
                .primary()
                .heading("Card 2"),
        )
        .after_cards(Html::text("[explicit-after-cards]"));

    let html = page.document_with_ctx(&Layout::new(), "csrf-1", true, &ctx, "/account");

    assert!(
        !html.contains("[should-not-fire-on-card-form]"),
        "workspace card forms must not fire AccountHook::Form*: {html}"
    );
    let nav_before = html.find("[ws-nav-before]").expect("WorkspaceNavBefore");
    let nav_open = html.find("<nav class=\"kxed-account-nav\"").expect("nav");
    let nav_close = html.find("</nav>").expect("nav close");
    let nav_after = html.find("[ws-nav-after]").expect("WorkspaceNavAfter");
    assert!(nav_before < nav_open && nav_open < nav_close && nav_close < nav_after);

    // after_cards 与 PageAfter 必须位于最后一张卡片 </section></div> 之外
    let last_card_close = html.rfind("</section>").expect("last card close");
    let cards_close =
        last_card_close + html[last_card_close..].find("</div>").expect("cards close");
    let explicit_after = html
        .find("[explicit-after-cards]")
        .expect("explicit after_cards");
    let page_after = html.find("[ws-page-after]").expect("PageAfter");
    assert!(
        cards_close < explicit_after && explicit_after < page_after,
        "after_cards and PageAfter must render after .kxed-account-cards: {html}"
    );
}

#[test]
fn user_menu_renders_shell_profile_before_and_after_hooks() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::html(
        ShellHook::UserMenuProfileBefore,
        |_| Html::text("[profile-before]"),
    ));
    registry.add(RenderHookRegistration::html(
        ShellHook::UserMenuProfileAfter,
        |_| Html::text("[profile-after]"),
    ));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let html = ctx.render(UserMenu::make("Alice")).__rendered().to_string();

    let before = html
        .find("[profile-before]")
        .expect("UserMenuProfileBefore");
    let header = html
        .find("kxed-user-menu-header")
        .expect("user menu header");
    let after = html.find("[profile-after]").expect("UserMenuProfileAfter");
    let items = html.find("kxed-user-menu-items").expect("user menu items");
    assert!(before < header && header < after && after < items);
}
