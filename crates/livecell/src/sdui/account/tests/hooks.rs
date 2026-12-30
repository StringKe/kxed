use crate::Layout;
use crate::hooks::{
    AccountHook, HookAccountPageKind, HookAmbient, HookScope, PageHook, RenderHookRegistration,
    RenderHookRegistry, RenderHookRuntime, ShellHook,
};
use crate::sdui::{AccountForm, AccountInput, AccountPage, RenderCtx, SchemaRender, UserMenu};

#[test]
fn single_account_page_fires_simple_page_and_main_form_hooks_in_order() {
    let mut registry = RenderHookRegistry::new();
    let scope = HookScope::AccountPage(HookAccountPageKind::Login);
    registry.add(RenderHookRegistration::new(
        PageHook::SimplePageStart,
        |_, sink| sink.buf.push_escaped("[simple-start]"),
    ));
    registry.add(RenderHookRegistration::new(
        PageHook::SimplePageEnd,
        |_, sink| sink.buf.push_escaped("[simple-end]"),
    ));
    registry.add(
        RenderHookRegistration::new(AccountHook::PageBefore, |_, sink| {
            sink.buf.push_escaped("[page-before]")
        })
        .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::new(AccountHook::PageAfter, |_, sink| {
            sink.buf.push_escaped("[page-after]")
        })
        .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::new(AccountHook::FormBefore, |_, sink| {
            sink.buf.push_escaped("[form-before]")
        })
        .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::new(AccountHook::FormAfter, |_, sink| {
            sink.buf.push_escaped("[form-after]")
        })
        .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::new(AccountHook::FormActionsBefore, |_, sink| {
            sink.buf.push_escaped("[act-before]")
        })
        .scope(scope.clone()),
    );
    registry.add(
        RenderHookRegistration::new(AccountHook::FormActionsAfter, |_, sink| {
            sink.buf.push_escaped("[act-after]")
        })
        .scope(scope),
    );

    let ambient = HookAmbient::new().with_account_page(HookAccountPageKind::Login);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let page = AccountPage::new("Sign in")
        .form(
            AccountForm::new("/account/login", "Sign in")
                .primary()
                .main_form()
                .input(AccountInput::text("username", "Username", "")),
        )
        .child("[register-link]");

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
    registry.add(RenderHookRegistration::new(
        AccountHook::PageBefore,
        |_, sink| sink.buf.push_escaped("[ws-page-before]"),
    ));
    registry.add(RenderHookRegistration::new(
        AccountHook::PageAfter,
        |_, sink| sink.buf.push_escaped("[ws-page-after]"),
    ));
    registry.add(RenderHookRegistration::new(
        AccountHook::WorkspaceNavBefore,
        |_, sink| sink.buf.push_escaped("[ws-nav-before]"),
    ));
    registry.add(RenderHookRegistration::new(
        AccountHook::WorkspaceNavAfter,
        |_, sink| sink.buf.push_escaped("[ws-nav-after]"),
    ));
    registry.add(RenderHookRegistration::new(
        AccountHook::FormBefore,
        |_, sink| sink.buf.push_escaped("[should-not-fire-on-card-form]"),
    ));

    let ambient = HookAmbient::new().with_account_page(HookAccountPageKind::Profile);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);

    // 工作区多张卡片表单（即使带 .primary() 样式）不调用 .main_form()，不触发 FormBefore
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
        .after_cards("[explicit-after-cards]");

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
    registry.add(RenderHookRegistration::new(
        ShellHook::UserMenuProfileBefore,
        |_, sink| sink.buf.push_escaped("[profile-before]"),
    ));
    registry.add(RenderHookRegistration::new(
        ShellHook::UserMenuProfileAfter,
        |_, sink| sink.buf.push_escaped("[profile-after]"),
    ));

    let runtime = RenderHookRuntime::new(&registry, HookAmbient::new());
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let html = ctx.render_to_string(UserMenu::make("Alice"));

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

#[test]
fn hook_renders_form_card_with_builtin_markup_and_csrf() {
    let mut registry = RenderHookRegistry::new();
    registry.add(RenderHookRegistration::new(
        AccountHook::PageAfter,
        |hook, sink| {
            AccountForm::new("/account/rename", "Save")
                .heading("Rename")
                .input(AccountInput::text("username", "Username", "alice").required())
                .render_card_to("rename", hook, sink)
        },
    ));
    let ambient = HookAmbient::new().with_account_page(HookAccountPageKind::Login);
    let runtime = RenderHookRuntime::new(&registry, ambient);
    let ctx = RenderCtx::new("test", 0).with_hook_runtime(runtime);
    let html = AccountPage::new("Account").document_with_ctx(
        &Layout::new(),
        "csrf-9",
        true,
        &ctx,
        "/account",
    );

    for needle in [
        "class=\"kxed-account-card\" id=\"kxed-account-card-rename\"",
        "data-section=\"rename\"",
        "action=\"/account/rename\"",
        "name=\"csrf\" value=\"csrf-9\"",
        "kxed-field",
        "kxed-required",
        "name=\"username\"",
    ] {
        assert!(html.contains(needle), "{needle}: {html}");
    }
}
