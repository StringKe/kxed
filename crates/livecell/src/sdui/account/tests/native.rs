use crate::sdui::{AccountForm, AccountInput, AccountPage};

#[test]
fn native_forms_preserve_composition_order_labels_and_safe_values() {
    let html = AccountPage::new("Account <settings>")
        .lang("zh-CN")
        .child("Before form")
        .form(
            AccountForm::new("/account/profile", "Save")
                .heading("Profile")
                .input(AccountInput::text("display_name", "Display name", "A\"<B>"))
                .input(AccountInput::new_password("password", "Password")),
        )
        .child("After form")
        .error("Invalid <name>")
        .document("csrf-token");
    assert!(html.contains("lang=\"zh-CN\""));
    assert!(html.contains("Account &lt;settings&gt;"));
    assert!(html.contains("role=\"alert\""));
    assert!(html.contains("Invalid &lt;name&gt;"));
    assert!(html.contains("method=\"post\""));
    let csrf = html
        .split("<input")
        .filter_map(|part| part.split_once('>'))
        .map(|(tag, _)| tag)
        .find(|tag| tag.contains("name=\"csrf\""))
        .expect("CSRF input");
    assert!(csrf.contains("value=\"csrf-token\""));
    assert!(html.contains("A&quot;&lt;B&gt;"));
    let before = html.find("Before form").unwrap();
    let form = html.find("<form ").unwrap();
    let after = html.find("After form").unwrap();
    assert!(before < form && form < after);
    let password = html
        .split("<input ")
        .find(|input| input.contains("name=\"password\""))
        .unwrap()
        .split('>')
        .next()
        .unwrap();
    assert!(password.contains("autocomplete=\"new-password\""));
    assert!(!password.contains("value="));
    assert!(!html.contains("data-livecell-model"));
    assert!(!html.contains("--kxed-brand"));
    assert!(
        html.contains("--kxed-primary:"),
        "theme tokens ship with the page"
    );
    let submit = html
        .split("<button")
        .find(|button| button.contains(">Save<"))
        .expect("submit button");
    assert!(
        submit.contains("kxed-button kxed-button-default"),
        "{submit}"
    );
    assert!(!submit.contains("kxed-button-outlined"), "{submit}");
    assert!(!submit.contains("kxed-color-primary"), "{submit}");
}

fn field_of<'a>(html: &'a str, name: &str) -> &'a str {
    let body = html.find("<body").map_or(html, |at| &html[at..]);
    let input = body
        .find(&format!("name=\"{name}\""))
        .unwrap_or_else(|| panic!("{name} input"));
    let start = body[..input]
        .rfind("<div class=\"kxed-field")
        .expect("field wrapper");
    let end = start + body[start..].find("</div>").expect("wrapper end");
    &body[start..end]
}

#[test]
fn form_error_is_an_alert_and_marks_no_field_invalid() {
    let html = AccountPage::new("Sign in")
        .form(
            AccountForm::new("/login", "Sign in")
                .error("Too many attempts")
                .input(AccountInput::current_password("password", "Password")),
        )
        .document("csrf");
    let body = &html[html.find("<body").expect("body")..];
    let alert = body.find("role=\"alert\"").expect("alert");
    let message = body.find("Too many attempts").expect("message");
    let input = body.find("id=\"kxed-account-0-password\"").expect("input");
    assert!(alert < message && message < input, "{body}");
    assert!(!body.contains("aria-invalid=\"true\""), "{body}");
}

#[test]
fn native_inputs_reuse_the_sdui_field_shell_and_required_mark() {
    let html = AccountPage::new("Sign in")
        .form(
            AccountForm::new("/login", "Sign in")
                .primary()
                .input(
                    AccountInput::text("username", "Username", "ada")
                        .required()
                        .error("Unknown user"),
                )
                .input(AccountInput::current_password("password", "Password").required())
                .input(AccountInput::text("nickname", "Nickname", ""))
                .input(AccountInput::checkbox("remember", "Remember me", true)),
        )
        .document("csrf");
    let username = field_of(&html, "username");
    assert!(
        username.starts_with("<div class=\"kxed-field\""),
        "{username}"
    );
    let label = username.find("class=\"kxed-label\"").expect("label");
    let required = username.find("class=\"kxed-required\"").expect("mark");
    let wrap = username.find("class=\"kxed-input-wrap\"").expect("wrap");
    let control = username.find("class=\"kxed-input\"").expect("input");
    assert!(
        label < required && required < wrap && wrap < control,
        "{username}"
    );
    assert!(username.contains("aria-required=\"true\""), "{username}");
    assert!(
        username.contains("aria-describedby=\"kxed-account-0-username-error\""),
        "{username}"
    );
    let error = html
        .split("<p ")
        .map(|rest| &rest[..rest.find('>').unwrap_or(rest.len())])
        .find(|tag| tag.contains("id=\"kxed-account-0-username-error\""))
        .expect("error paragraph");
    assert!(error.contains("class=\"kxed-error\""), "{error}");
    assert!(!error.contains(" hidden"), "{error}");
    let wrap_at = html.find("kxed-input-wrap").expect("input wrap");
    let error_at = html.find("Unknown user").expect("error text");
    assert!(wrap_at < error_at, "the error sits below the control");

    let password = field_of(&html, "password");
    assert!(
        password.contains("autocomplete=\"current-password\""),
        "{password}"
    );
    assert!(password.contains("aria-required=\"true\""), "{password}");

    let nickname = field_of(&html, "nickname");
    assert!(!nickname.contains("kxed-required"), "{nickname}");
    assert!(!nickname.contains(" required"), "{nickname}");

    let remember = field_of(&html, "remember");
    assert!(remember.contains("kxed-checkbox-field"), "{remember}");
    let checkbox = remember.find("class=\"kxed-checkbox\"").expect("checkbox");
    let label = remember.find("class=\"kxed-label\"").expect("label");
    assert!(
        checkbox < label,
        "the box precedes its label like a SDUI Checkbox"
    );
    assert!(!remember.contains("kxed-required"), "{remember}");

    let submit = html
        .split("<button")
        .skip(1)
        .find(|button| button.contains(">Sign in<"))
        .expect("submit button");
    assert!(
        submit.contains("kxed-button kxed-color-primary"),
        "{submit}"
    );
}

#[test]
fn native_account_presentation_accepts_an_application_theme() {
    let html = AccountPage::new("Profile")
        .class("example-account")
        .style(crate::sdui::Style {
            source: crate::sdui::AssetSource::File {
                logical_path: "assets/example-account.css",
                content: ".example-account { color: navy; }",
            },
        })
        .notice("Saved")
        .document("");
    assert!(html.contains("kxed-account-page example-account"));
    assert!(html.contains(".example-account { color: navy; }"));
    assert!(html.contains("role=\"status\""));
}

#[test]
fn a_headless_page_keeps_the_document_title_without_a_visible_heading() {
    let html = AccountPage::new("Page not found")
        .headless()
        .child("result body")
        .document("csrf");
    assert!(html.contains("<title>Page not found</title>"), "{html}");
    assert!(!html.contains("<h1"), "{html}");
    assert!(html.contains("result body"), "{html}");
}

#[test]
fn account_page_writes_text_direction_from_lang_tag() {
    let rtl = AccountPage::new("تسجيل الدخول").lang("ar").document("csrf");
    let rtl_html_tag = rtl
        .split("<html ")
        .nth(1)
        .and_then(|rest| rest.split('>').next())
        .expect("rtl html tag");
    assert!(
        rtl_html_tag.contains("lang=\"ar\"") && rtl_html_tag.contains("dir=\"rtl\""),
        "{rtl}"
    );

    let ltr = AccountPage::new("登录").lang("zh-CN").document("csrf");
    let ltr_html_tag = ltr
        .split("<html ")
        .nth(1)
        .and_then(|rest| rest.split('>').next())
        .expect("ltr html tag");
    assert!(
        ltr_html_tag.contains("lang=\"zh-CN\"") && ltr_html_tag.contains("dir=\"ltr\""),
        "{ltr}"
    );
}

#[test]
fn workspace_renders_default_brand_fallback_and_custom_cross_page_nav() {
    use crate::sdui::AccountNavItem;
    let html = crate::sdui::strip_kx_anchors(
        &AccountPage::new("登录设备")
            .lang("zh-CN")
            .brand_title("个人中心")
            .nav(vec![
                AccountNavItem::new("个人资料", "/account/profile#kxed-account-card-0"),
                AccountNavItem::new("登录设备", "/account/sessions")
                    .divider_before()
                    .with_current(true),
            ])
            .workspace("/account/profile", "返回账户页")
            .document("csrf"),
    );
    assert!(html.contains("kxed-account-bar-inner"), "{html}");
    assert!(html.contains("kxed-account-brand-fallback"), "{html}");
    assert!(html.contains("个人中心"), "{html}");
    assert!(html.contains("kxed-account-nav-divider"), "{html}");
    assert!(
        html.contains("aria-current=\"page\" href=\"/account/sessions\">登录设备</a>"),
        "{html}"
    );
}

#[test]
fn warning_form_submits_with_the_warning_color() {
    let html = AccountPage::new("Impersonate")
        .form(AccountForm::new("/impersonate", "Continue").warning())
        .document("csrf");
    assert!(
        html.contains("<button type=\"submit\" class=\"kxed-button kxed-color-warning\""),
        "{html}"
    );
}
