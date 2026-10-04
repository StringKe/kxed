use crate::{AccountForm, AccountInput, AccountPage, Html};

#[test]
fn native_forms_preserve_composition_order_labels_and_safe_values() {
    let html = AccountPage::new("Account <settings>")
        .lang("zh-CN")
        .child(Html::text("Before form"))
        .form(
            AccountForm::new("/account/profile", "Save")
                .heading("Profile")
                .input(AccountInput::text("display_name", "Display name", "A\"<B>"))
                .input(AccountInput::password("password", "Password", true)),
        )
        .child(Html::text("After form"))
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
    assert!(submit.contains("kxed-color-default") && submit.contains("kxed-button-outlined"));
}

#[test]
fn native_account_presentation_accepts_an_application_theme() {
    let html = AccountPage::new("Profile")
        .class("example-account")
        .style(crate::Style {
            source: crate::AssetSource::File {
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
