//! SeaORM + SQLite 端到端回归测试：验证 `totp-confirm` 跳转 `/account/profile` 后一次性展示 8 个恢复码（二次刷新销毁），
//! 以及 `POST /account/totp/recovery-codes` 重新生成恢复码（错码不作废旧码、正码作废旧码、一次性展示、写审计日志、旧码不可用新码可用）。

use super::seaorm::{database, plugin, PASSWORD, TOTP_KEY};
use super::support::Browser;
use crate::livecell::LivecellPlugin;
use crate::seaorm::sea_orm::{ConnectionTrait, DatabaseConnection, Statement};
use axum::http::StatusCode;
use axum::Router;
use kxed_livecell::fly::account::{NewAccount, RECOVERY_CODES};
use kxed_livecell::fly::seaorm::account::{totp_code, STEP_SECONDS};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

fn extract_first_copy_value(html: &str) -> String {
    let marker = "data-livecell-copy=\"";
    let start = html.find(marker).expect("copy button missing") + marker.len();
    let end = html[start..].find('"').expect("unterminated copy attr");
    html[start..start + end].to_owned()
}

fn extract_recovery_codes(html: &str) -> Vec<String> {
    let marker = "<li class=\"kxed-recovery-code\">";
    let mut rest = html;
    let mut codes = Vec::new();
    while let Some(pos) = rest.find(marker) {
        let after = &rest[pos + marker.len()..];
        let end = after.find("</li>").expect("unterminated recovery code li");
        codes.push(after[..end].to_owned());
        rest = &after[end + 5..];
    }
    codes
}

fn wrong_code(right: &str) -> &'static str {
    if right == "000000" {
        "111111"
    } else {
        "000000"
    }
}

async fn wait_for_regen_audit(db: &DatabaseConnection, subject_id: &str) -> Vec<(String, String)> {
    let stmt = Statement::from_string(
        db.get_database_backend(),
        format!(
            "SELECT action, changes FROM kxed_audit_log WHERE kind = 'auth' AND subject_id = '{subject_id}' AND action = 'recovery_codes_regenerated' ORDER BY id"
        ),
    );
    for _ in 0..40 {
        let rows: Vec<(String, String)> = db
            .query_all_raw(stmt.clone())
            .await
            .unwrap()
            .into_iter()
            .map(|row| {
                (
                    row.try_get_by_index::<String>(0).unwrap(),
                    row.try_get_by_index::<String>(1).unwrap(),
                )
            })
            .collect();
        if !rows.is_empty() {
            return rows;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    Vec::new()
}

#[tokio::test]
async fn totp_confirm_and_regenerate_recovery_codes_flash_once_and_audit() {
    let fly = plugin().with_audit_log();
    let accounts = fly.accounts().clone();
    let mut running = database()
        .config_override("fly.accounts.totp_key", TOTP_KEY)
        .plugin(LivecellPlugin::new())
        .plugin(fly)
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let db = running.require_state::<DatabaseConnection>().unwrap();
    let admin = accounts.admin().unwrap();
    admin.create_tenant("acme", "Acme").await.unwrap();
    let alice_id = admin
        .create_user(NewAccount {
            username: "alice",
            display_name: "Alice",
            password: PASSWORD,
        })
        .await
        .unwrap();
    admin
        .add_member_in_tenant(alice_id, "acme", "admin")
        .await
        .unwrap();

    let router = running.http().unwrap();
    let mut browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    let mut other_browser = Browser {
        router: router.clone(),
        cookie: None,
    };

    for b in [&mut browser, &mut other_browser] {
        let login = b.get("/account/login").await;
        let posted = b
            .post(
                "/account/login",
                &login.csrf(),
                &[("username", "alice"), ("password", PASSWORD)],
            )
            .await;
        assert_eq!(posted.status, StatusCode::SEE_OTHER, "{}", posted.html);
    }

    // 1. 开始绑定 TOTP 并取出待确认的密钥与 8 个恢复码。
    let profile = browser.get("/account/profile").await;
    assert_eq!(profile.status, StatusCode::OK, "{}", profile.html);
    let setup = browser
        .post(
            "/account/totp-start",
            &profile.csrf(),
            &[("current_password", PASSWORD)],
        )
        .await;
    assert_eq!(setup.status, StatusCode::OK, "{}", setup.html);
    let secret_b32 = extract_first_copy_value(&setup.html);
    let secret_bytes = data_encoding::BASE32_NOPAD
        .decode(secret_b32.as_bytes())
        .expect("valid base32 secret");
    let initial_codes = extract_recovery_codes(&setup.html);
    assert_eq!(initial_codes.len(), RECOVERY_CODES);

    // 2. 提交 6 位码确认启用：303 跳转 /account/profile，不踢回登录页，且 URL 不含恢复码。
    let step = now_secs() / STEP_SECONDS;
    let confirm_code = totp_code(&secret_bytes, step - 1);
    let confirmed = browser
        .post(
            "/account/totp-confirm",
            &setup.csrf(),
            &[("code", confirm_code.as_str())],
        )
        .await;
    assert_eq!(
        confirmed.status,
        StatusCode::SEE_OTHER,
        "{}",
        confirmed.html
    );
    assert_eq!(confirmed.location.as_deref(), Some("/account/profile"));

    // 另一端旧会话被安全戳轮换立即作废。
    let other_after = other_browser.get("/account/profile").await;
    assert!(
        other_after.status.is_redirection(),
        "expected redirect for revoked session, got {}",
        other_after.status
    );

    // 3. 首次进入 /account/profile 一次性展示全部 8 个恢复码与复制按钮。
    let after_confirm = browser.get("/account/profile").await;
    assert_eq!(
        after_confirm.status,
        StatusCode::OK,
        "{}",
        after_confirm.html
    );
    assert!(
        after_confirm
            .html
            .contains("data-kxed-recovery-codes-once=\"true\""),
        "{}",
        after_confirm.html
    );
    let flashed_initial = extract_recovery_codes(&after_confirm.html);
    assert_eq!(flashed_initial, initial_codes);
    assert!(
        after_confirm.html.contains(&format!(
            "data-livecell-copy=\"{}\"",
            initial_codes.join("\n")
        )),
        "{}",
        after_confirm.html
    );
    assert!(
        after_confirm.html.contains("/account/totp/recovery-codes"),
        "{}",
        after_confirm.html
    );

    // 4. 二次刷新 /account/profile 不再展示任何明文恢复码（一次性销毁）。
    let refreshed = browser.get("/account/profile").await;
    assert_eq!(refreshed.status, StatusCode::OK, "{}", refreshed.html);
    assert!(!refreshed.html.contains("data-kxed-recovery-codes-once"));
    for code in &initial_codes {
        assert!(
            !refreshed.html.contains(code),
            "code leaked after refresh: {code}"
        );
    }

    // 5. 重新生成恢复码：输错 6 位码拒绝，不作废旧恢复码。
    let next_code = totp_code(&secret_bytes, step);
    let bad_regen = browser
        .post(
            "/account/totp/recovery-codes",
            &refreshed.csrf(),
            &[("code", wrong_code(&next_code))],
        )
        .await;
    assert_eq!(
        bad_regen.status,
        StatusCode::UNAUTHORIZED,
        "{}",
        bad_regen.html
    );

    // 6. 正确 6 位码重新生成恢复码：303 -> /account/profile，一次性展示新 8 个恢复码。
    let regen = browser
        .post(
            "/account/totp/recovery-codes",
            &bad_regen.csrf(),
            &[("code", next_code.as_str())],
        )
        .await;
    assert_eq!(regen.status, StatusCode::SEE_OTHER, "{}", regen.html);
    assert_eq!(regen.location.as_deref(), Some("/account/profile"));

    let after_regen = browser.get("/account/profile").await;
    assert_eq!(after_regen.status, StatusCode::OK, "{}", after_regen.html);
    assert!(after_regen
        .html
        .contains("data-kxed-recovery-codes-once=\"true\""));
    let new_codes = extract_recovery_codes(&after_regen.html);
    assert_eq!(new_codes.len(), RECOVERY_CODES);
    assert_ne!(new_codes, initial_codes);

    // 二次刷新后新恢复码不再展示。
    let after_regen_refresh = browser.get("/account/profile").await;
    assert!(!after_regen_refresh
        .html
        .contains("data-kxed-recovery-codes-once"));
    for code in &new_codes {
        assert!(!after_regen_refresh.html.contains(code));
    }

    // 7. 审计日志已落库且不含任何明文恢复码。
    let audit_rows = wait_for_regen_audit(&db, &alice_id.to_string()).await;
    assert_eq!(
        audit_rows.len(),
        1,
        "expected 1 recovery_codes_regenerated audit row"
    );
    for code in initial_codes.iter().chain(new_codes.iter()) {
        assert!(
            !audit_rows[0].1.contains(code),
            "audit log leaked recovery code"
        );
    }

    // 8. 新浏览器走登录挑战：旧恢复码被拒，新恢复码通过。
    let mut challenge_browser = Browser {
        router: router.clone(),
        cookie: None,
    };
    let login = challenge_browser.get("/account/login").await;
    let step1 = challenge_browser
        .post(
            "/account/login",
            &login.csrf(),
            &[("username", "alice"), ("password", PASSWORD)],
        )
        .await;
    assert_eq!(step1.location.as_deref(), Some("/account/challenge"));

    let challenge_page = challenge_browser.get("/account/challenge").await;
    let old_code_attempt = challenge_browser
        .post(
            "/account/challenge",
            &challenge_page.csrf(),
            &[("code", initial_codes[0].as_str())],
        )
        .await;
    assert_eq!(
        old_code_attempt.status,
        StatusCode::UNAUTHORIZED,
        "old recovery code must be invalidated"
    );

    let new_code_attempt = challenge_browser
        .post(
            "/account/challenge",
            &old_code_attempt.csrf(),
            &[("code", new_codes[0].as_str())],
        )
        .await;
    assert_eq!(
        new_code_attempt.status,
        StatusCode::SEE_OTHER,
        "new recovery code must succeed: {}",
        new_code_attempt.html
    );

    running.shutdown().await.unwrap();
}
