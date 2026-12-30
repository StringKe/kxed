use super::AccountInput;
use crate::sdui::{AccountForm, AccountPage};

#[test]
fn password_reveal_labels_follow_page_locale_and_allow_override() {
    let zh_doc = AccountPage::new("登录")
        .lang("zh-CN")
        .form(
            AccountForm::new("/login", "登录")
                .input(AccountInput::current_password("password", "密码")),
        )
        .document("csrf");
    assert!(zh_doc.contains("aria-label=\"显示密码\""), "{zh_doc}");
    assert!(!zh_doc.contains("data-kxed-hide-label"), "{zh_doc}");

    let custom_doc = AccountPage::new("登录")
        .lang("zh-CN")
        .form(
            AccountForm::new("/login", "登录")
                .input(AccountInput::current_password("password", "密码").reveal_label("查看口令")),
        )
        .document("csrf");
    assert!(
        custom_doc.contains("aria-label=\"查看口令\""),
        "{custom_doc}"
    );
}

#[test]
fn onepassword_attributes_and_reveal_button_focus_semantics() {
    let doc = AccountPage::new("Sign in")
        .form(
            AccountForm::new("/login", "Sign in")
                .input(
                    AccountInput::text("username", "Username", "")
                        .autocomplete("username webauthn"),
                )
                .input(AccountInput::current_password("password", "Password"))
                .input(
                    AccountInput::text("code", "Code", "")
                        .autocomplete("one-time-code")
                        .inputmode("numeric"),
                )
                .input(AccountInput::text("nickname", "Nickname", "")),
        )
        .document("csrf");

    assert!(doc.contains("autocomplete=\"username webauthn\""), "{doc}");
    assert!(doc.contains("autocomplete=\"current-password\""), "{doc}");
    assert!(
        doc.contains("autocomplete=\"one-time-code\"") && doc.contains("inputmode=\"numeric\""),
        "{doc}"
    );
    // 非凭据普通文本输入自动附加 data-1p-ignore="true" + autocomplete="off"
    let nick_tag = tag_containing(&doc, "name=\"nickname\"");
    assert!(
        nick_tag.contains("autocomplete=\"off\"") && nick_tag.contains("data-1p-ignore=\"true\""),
        "{nick_tag}"
    );
    // 用户名与密码框不带 data-1p-ignore
    let user_tag = tag_containing(&doc, "name=\"username\"");
    assert!(!user_tag.contains("data-1p-ignore"), "{user_tag}");
    // 密码显隐按钮是 type="button" 的 ActionIcon，键盘能到达。
    let toggle_tag = tag_containing(&doc, "data-kxed-password-toggle=");
    assert!(
        toggle_tag.contains("type=\"button\"") && !toggle_tag.contains("tabindex"),
        "{toggle_tag}"
    );
}

#[test]
fn reveal_toggle_is_the_shared_action_icon() {
    use crate::sdui::fields::reveal;
    let doc = AccountPage::new("登录")
        .form(
            AccountForm::new("/login", "登录")
                .input(AccountInput::current_password("password", "密码")),
        )
        .document("csrf");
    let tag = tag_containing(&doc, "data-kxed-password-toggle=");
    let shared = reveal::html(&reveal::button("Show"));
    let shared_tag = &shared[..shared.find('>').unwrap()];
    for class in [
        "kxed-action-icon",
        "kxed-button-subtle",
        "kxed-color-gray",
        "kxed-reveal-toggle",
    ] {
        assert!(
            tag.contains(class) && shared_tag.contains(class),
            "{class}: {tag}"
        );
    }
    assert!(
        tag.contains("aria-pressed=\"false\"") && tag.contains("aria-label=\"Show 密码\""),
        "{tag}"
    );
    assert!(
        doc.find("kxed-affix").unwrap() < doc.find("data-kxed-password-toggle=").unwrap(),
        "{doc}"
    );
}

#[test]
fn tooltip_renders_a_labelled_question_mark_instead_of_visible_text() {
    let doc = AccountPage::new("账户")
        .lang("zh-CN")
        .form(
            AccountForm::new("/account/password", "改密").input(
                AccountInput::new_password("password", "新密码")
                    .required()
                    .tooltip("至少 12 个字符"),
            ),
        )
        .document("csrf");

    let mark = tag_containing(&doc, "kxed-field-tooltip\"");
    assert!(
        mark.contains("type=\"button\"") && mark.contains("aria-label=\"更多说明\""),
        "{mark}"
    );
    let panel = tag_containing(&doc, "role=\"tooltip\"");
    assert!(
        panel.contains("id=\"kxed-tooltip-kxed-account-0-password\"") && panel.contains("hidden"),
        "{panel}"
    );
    assert!(
        tag_containing(&doc, "name=\"password\"")
            .contains("aria-describedby=\"kxed-tooltip-kxed-account-0-password\""),
        "{doc}"
    );
    assert!(!doc.contains("class=\"kxed-helper\""), "{doc}");
}

#[test]
fn length_limits_reach_the_input() {
    let doc = AccountPage::new("Sign in")
        .form(
            AccountForm::new("/login", "Sign in")
                .input(
                    AccountInput::text("username", "Username", "")
                        .min_length(3)
                        .max_length(32),
                )
                .input(AccountInput::text("nickname", "Nickname", "")),
        )
        .document("csrf");
    let username = tag_containing(&doc, "name=\"username\"");
    assert!(username.contains("minlength=\"3\""), "{username}");
    assert!(username.contains("maxlength=\"32\""), "{username}");
    let nickname = tag_containing(&doc, "name=\"nickname\"");
    assert!(!nickname.contains("minlength"), "{nickname}");
    assert!(nickname.contains("maxlength=\"4096\""), "{nickname}");
}

fn tag_containing<'a>(doc: &'a str, needle: &str) -> &'a str {
    let idx = doc
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}"));
    &doc[doc[..idx].rfind('<').unwrap()..idx + doc[idx..].find('>').unwrap()]
}
