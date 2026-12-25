use super::list::credential_list;
use super::{login_passkey_block, register_card};
use crate::auth::PasskeyCredential;
use crate::livecell::fly::FlyAccounts;
use crate::livecell::fly::http::words::Words;
use kxed_livecell::fly::account::{AccountError, AccountProfile, AccountService, AccountTenant};
use kxed_livecell::{RenderSsrExt, ViewAsset, Viewer};
use std::sync::Arc;

struct DummyService;

impl AccountService for DummyService {
    async fn is_session_valid(&self, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(false)
    }
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, AccountError> {
        Ok(false)
    }
    async fn profile(&self, _: &Viewer) -> Result<AccountProfile, AccountError> {
        Err(AccountError::SignedOut)
    }
    async fn update_profile(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Ok(())
    }
    async fn tenants(&self, _: &Viewer) -> Result<Vec<AccountTenant>, AccountError> {
        Ok(Vec::new())
    }
    async fn select_tenant(&self, _: &Viewer, _: &str) -> Result<(), AccountError> {
        Ok(())
    }
}

fn sample_cred(id: i64, last_used_at: Option<i64>) -> PasskeyCredential {
    PasskeyCredential {
        id,
        subject: "u-1".to_owned(),
        credential_id: b"cred-1".to_vec(),
        passkey_json: "{}".to_owned(),
        name: "MacBook Pro".to_owned(),
        transports: vec!["internal".to_owned()],
        sign_count: 1,
        created_at: 1_700_000_000,
        last_used_at,
    }
}

#[test]
fn passkey_list_uses_local_time_and_delete_confirmation() {
    let accounts =
        FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
    let words = Words::english();
    let creds = [sample_cred(42, Some(1_700_000_500))];
    let rendered = credential_list(&accounts, &words, &creds, "csrf-tok", Some("/admin"), false);
    let html = rendered.as_str();

    // 创建时间与最后使用时间都通过 <time data-livecell-local-time="datetime"> 输出，带 ISO datetime 与 title 悬停提示
    assert_eq!(
        html.matches(r#"data-livecell-local-time="datetime""#)
            .count(),
        2,
        "{html}"
    );
    assert!(
        html.contains(r#"datetime="2023-11-14T22:13:20Z""#),
        "{html}"
    );
    assert!(
        html.contains(r#"title="2023-11-14 22:13:20 UTC+00:00""#),
        "{html}"
    );
    assert!(
        html.contains("><!--kx:t-->2023-11-14 22:13:20<!--/kx:t--></time>"),
        "{html}"
    );
    assert!(
        html.contains(r#"datetime="2023-11-14T22:21:40Z""#),
        "{html}"
    );
    assert!(
        html.contains(r#"title="2023-11-14 22:21:40 UTC+00:00""#),
        "{html}"
    );
    assert!(
        html.contains("><!--kx:t-->2023-11-14 22:21:40<!--/kx:t--></time>"),
        "{html}"
    );
    assert!(
        !html.contains(" UTC<!--/kx:t--></time>") && !html.contains(" UTC</time>"),
        "must not render UTC suffix in body text: {html}"
    );

    let dubai_words = Words::chinese().with_timezone("Asia/Dubai");
    let dubai_rendered = credential_list(
        &accounts,
        &dubai_words,
        &creds,
        "csrf-tok",
        Some("/admin"),
        false,
    );
    let dubai_html = dubai_rendered.as_str();
    assert!(
        dubai_html.contains(r#"data-livecell-tz="Asia/Dubai""#),
        "{dubai_html}"
    );
    assert!(
        dubai_html.contains(r#"title="2023-11-15 02:13:20 UTC+04:00""#),
        "{dubai_html}"
    );
    assert!(
        dubai_html.contains("><!--kx:t-->2023-11-15 02:13:20<!--/kx:t--></time>"),
        "{dubai_html}"
    );

    // 删除按钮包在二次确认 <details> 中，先展开确认提示再提交删除表单
    assert!(
        html.contains("<details class=\"kxed-fly-sessions-details\">"),
        "{html}"
    );
    assert!(html.contains("<summary"), "{html}");
    assert!(html.contains("kxed-fly-sessions-confirm"), "{html}");
    assert!(html.contains("Delete this passkey?"), "{html}");
    assert!(
        html.contains(r#"action="/account/passkeys/delete""#),
        "{html}"
    );
    assert!(html.contains(r#"data-kxed-submit-guard="true""#), "{html}");
}

#[test]
fn passkey_never_used_renders_single_local_time() {
    let accounts =
        FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
    let words = Words::english();
    let creds = [sample_cred(99, None)];
    let rendered = credential_list(&accounts, &words, &creds, "csrf-tok", None, false);
    let html = rendered.as_str();

    assert_eq!(
        html.matches(r#"data-livecell-local-time="datetime""#)
            .count(),
        1,
        "{html}"
    );
    assert!(html.contains("Never used"), "{html}");
}

#[test]
fn composing_passkey_blocks_preserves_both_controls_and_one_script() {
    let accounts =
        FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
    let words = Words::english();
    let login = login_passkey_block(&accounts, &words, "csrf-tok");
    let register = register_card(&accounts, &words, "csrf-tok");
    assert_eq!(login.assets.items(), register.assets.items());

    let (html, assets) = (login, register).render_with_assets();
    assert!(html.contains("data-kxed-passkey-login="));
    assert!(html.contains("data-kxed-passkey-register="));
    assert!(matches!(
        assets.items(),
        [ViewAsset::Script { src, .. }] if src.ends_with("/kxed-passkey.js")
    ));
}

#[test]
fn passkey_page_renders_headings_fallback_human_transports_and_empty_state() {
    let accounts =
        FlyAccounts::new("/account", "/admin", Arc::new(DummyService)).expect("valid accounts");
    let zh = Words::chinese();
    let reg_rendered = register_card(&accounts, &zh, "csrf-tok");
    let reg_html = reg_rendered.as_str();
    assert!(reg_html.contains("<h2>"), "{reg_html}");
    assert!(
        reg_html.contains(r#"data-kxed-passkey-unsupported-fallback="true""#),
        "{reg_html}"
    );
    assert!(reg_html.contains("hidden"), "{reg_html}");

    let empty_rendered = credential_list(&accounts, &zh, &[], "csrf-tok", None, false);
    let empty_html = empty_rendered.as_str();
    assert!(empty_html.contains("<h2>"), "{empty_html}");
    assert!(empty_html.contains("kxed-empty"), "{empty_html}");
    assert!(
        empty_html.contains(r##"href="#kxed-passkey-name""##),
        "{empty_html}"
    );

    let mut cred = sample_cred(7, None);
    cred.transports = vec!["internal".to_owned(), "usb".to_owned(), "hybrid".to_owned()];
    let list_rendered = credential_list(&accounts, &zh, &[cred], "csrf-tok", None, false);
    let list_html = list_rendered.as_str();
    assert!(list_html.contains("本机设备"), "{list_html}");
    assert!(list_html.contains("USB 安全密钥"), "{list_html}");
    assert!(list_html.contains("手机或跨设备"), "{list_html}");
    assert!(!list_html.contains(">internal"), "{list_html}");
    assert!(list_html.contains("确认删除"), "{list_html}");
}
