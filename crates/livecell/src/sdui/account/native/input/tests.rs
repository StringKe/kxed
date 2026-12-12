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
    assert!(zh_doc.contains("data-kxed-show-label=\"显示\""), "{zh_doc}");
    assert!(zh_doc.contains("data-kxed-hide-label=\"隐藏\""), "{zh_doc}");
    assert!(zh_doc.contains("aria-label=\"显示\""), "{zh_doc}");

    let custom_doc = AccountPage::new("登录")
        .lang("zh-CN")
        .form(AccountForm::new("/login", "登录").input(
            AccountInput::current_password("password", "密码").reveal_labels("明文", "密文"),
        ))
        .document("csrf");
    assert!(
        custom_doc.contains("data-kxed-show-label=\"明文\""),
        "{custom_doc}"
    );
    assert!(
        custom_doc.contains("data-kxed-hide-label=\"密文\""),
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
    // 密码显隐按钮确保 type="button" 且 tabindex="-1"
    let toggle_tag = tag_containing(&doc, "data-kxed-password-toggle=");
    assert!(
        toggle_tag.contains("type=\"button\"") && toggle_tag.contains("tabindex=\"-1\""),
        "{toggle_tag}"
    );
}

fn tag_containing<'a>(doc: &'a str, needle: &str) -> &'a str {
    let idx = doc
        .find(needle)
        .unwrap_or_else(|| panic!("missing {needle}"));
    &doc[doc[..idx].rfind('<').unwrap()..idx + doc[idx..].find('>').unwrap()]
}
