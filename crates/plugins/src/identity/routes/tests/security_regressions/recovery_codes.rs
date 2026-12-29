use super::{confirm_password, send_json, test_handle};
use crate::auth::{TOTP_STEP_SECONDS, TotpSecret};
use crate::identity::compat::UtcTimestamp;
use crate::identity::config::IdentityConfig;
use crate::identity::routes::IdentityRoutes;
use crate::identity::tests::SerialClock;
use kxed_core::http::{Method, Router, StatusCode};
use serde_json::{Value, json};
use std::time::Duration;

struct Enrolled {
    app: Router,
    login: Value,
    bearer: String,
    codes: Vec<String>,
    secret: TotpSecret,
    clock: SerialClock,
}

async fn challenge(app: &Router, login: &Value, code: &str) -> (StatusCode, Value) {
    let (status, body) = send_json(
        app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(login.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["status"], "challenge_required");
    send_json(
        app,
        Method::POST,
        "/api/auth/mfa/verify",
        None,
        Some(json!({"challenge_token": body["challenge_token"], "code": code})),
    )
    .await
}

impl Enrolled {
    async fn new() -> Self {
        let clock = SerialClock::lock().await;
        let app = IdentityRoutes::new(test_handle(IdentityConfig::default()))
            .prefix("/api/auth")
            .build();
        let login = json!({
            "identity_type": "username",
            "identifier": "recovery_reissue",
            "password": format!("Test-{}!", kxed_utils::id::next_id_i64())
        });
        let post = async |path: &str, token: Option<&str>, body: Option<Value>| {
            send_json(&app, Method::POST, path, token, body).await
        };
        assert_eq!(
            post("/api/auth/register", None, Some(login.clone()))
                .await
                .0,
            StatusCode::CREATED
        );
        let (status, user) = post("/api/auth/login", None, Some(login.clone())).await;
        assert_eq!(status, StatusCode::OK);
        let token = user["access_token"].as_str().unwrap();
        confirm_password(&app, token, login["password"].as_str().unwrap()).await;
        let (status, begin) = post("/api/auth/totp/begin", Some(token), None).await;
        assert_eq!(status, StatusCode::OK);
        let secret = TotpSecret::from_base32(begin["secret_base32"].as_str().unwrap()).unwrap();
        let codes: Vec<String> = serde_json::from_value(begin["recovery_codes"].clone()).unwrap();
        let now = UtcTimestamp::now().as_unix_secs();
        let step = now.div_euclid(TOTP_STEP_SECONDS);
        let code = secret.code(step);
        let (status, _) = post(
            "/api/auth/totp/confirm",
            Some(token),
            Some(json!({"code": code})),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, mfa) = challenge(&app, &login, &codes[0]).await;
        assert_eq!(status, StatusCode::OK);
        let bearer = mfa["access_token"].as_str().unwrap().to_owned();
        // 避开相邻时间步碰巧生成相同数字的情形，确保重复提交只能命中同一步。
        let next = (step + 1..=step + 4)
            .find(|&s| {
                let code = secret.code(s);
                code != secret.code(s - 1) && code != secret.code(s + 1)
            })
            .unwrap();
        clock.advance(Duration::from_secs((next * TOTP_STEP_SECONDS - now) as u64));
        Self {
            app,
            login,
            bearer,
            codes,
            secret,
            clock,
        }
    }

    async fn regenerate(&self, code: &str) -> (StatusCode, Value) {
        send_json(
            &self.app,
            Method::POST,
            "/api/auth/totp/recovery-codes",
            Some(&self.bearer),
            Some(json!({"code": code})),
        )
        .await
    }

    fn current_code(&self) -> String {
        self.secret.code(
            UtcTimestamp::now()
                .as_unix_secs()
                .div_euclid(TOTP_STEP_SECONDS),
        )
    }
}

#[tokio::test]
async fn rejected_recovery_code_remains_usable_for_one_login() {
    let account = Enrolled::new().await;
    let unused = &account.codes[1];
    let (status, reply) = account.regenerate(unused).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(reply["error"]["code"], "invalid_login_challenge");
    assert!(reply.get("recovery_codes").is_none());
    let login = async || challenge(&account.app, &account.login, unused).await.0;
    assert_eq!(login().await, StatusCode::OK);
    assert_eq!(login().await, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn authenticator_replaces_the_batch_and_the_same_step_cannot_be_replayed() {
    let account = Enrolled::new().await;
    let code = account.current_code();
    let (status, reply) = account.regenerate(&code).await;
    assert_eq!(status, StatusCode::OK);
    let new = reply["recovery_codes"].as_array().unwrap();
    assert_eq!(new.len(), account.codes.len());
    assert_eq!(account.regenerate(&code).await.0, StatusCode::UNAUTHORIZED);
    assert_eq!(
        challenge(&account.app, &account.login, &account.codes[1])
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        challenge(&account.app, &account.login, new[0].as_str().unwrap())
            .await
            .0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn recovery_codes_cannot_be_guessed_through_recent_auth() {
    let account = Enrolled::new().await;
    let confirm = async |code: &str| {
        send_json(
            &account.app,
            Method::POST,
            "/api/auth/recent-auth/confirm",
            Some(&account.bearer),
            Some(json!({"totp_code": code})),
        )
        .await
        .0
    };
    for _ in 0..5 {
        assert_eq!(
            confirm("not-a-recovery-code").await,
            StatusCode::UNAUTHORIZED
        );
    }
    let unused = &account.codes[1];
    assert_eq!(confirm(unused).await, StatusCode::TOO_MANY_REQUESTS);
    account.clock.advance(Duration::from_secs(3));
    assert_eq!(confirm(unused).await, StatusCode::OK);
}

/// 知道密码的人每猜一次都重新登录或确认一次密码，失败数照样累计；验对一个恢复码才清零。
#[tokio::test]
async fn proving_the_password_does_not_reset_wrong_code_failures() {
    let account = Enrolled::new().await;
    let confirm = json!({ "password": account.login["password"] });
    for _ in 0..5 {
        let (status, _) = challenge(&account.app, &account.login, "not-a-recovery-code").await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let _ = send_json(
            &account.app,
            Method::POST,
            "/api/auth/recent-auth/confirm",
            Some(&account.bearer),
            Some(confirm.clone()),
        )
        .await;
    }
    let login = async || {
        send_json(
            &account.app,
            Method::POST,
            "/api/auth/login",
            None,
            Some(account.login.clone()),
        )
        .await
        .0
    };
    assert_eq!(login().await, StatusCode::TOO_MANY_REQUESTS);
    account.clock.advance(Duration::from_secs(3));
    let (status, _) = challenge(&account.app, &account.login, &account.codes[1]).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = challenge(&account.app, &account.login, "not-a-recovery-code").await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(login().await, StatusCode::OK);
}

#[tokio::test]
async fn wrong_six_digit_codes_share_the_login_backoff() {
    let account = Enrolled::new().await;
    let now = UtcTimestamp::now().as_unix_secs();
    let wrong = ["000000", "111111", "222222", "333333"]
        .into_iter()
        .find(|code| account.secret.verify(code, now, None).is_none())
        .unwrap();
    for _ in 0..5 {
        assert_eq!(account.regenerate(wrong).await.0, StatusCode::UNAUTHORIZED);
    }
    let login = send_json(
        &account.app,
        Method::POST,
        "/api/auth/login",
        None,
        Some(account.login.clone()),
    )
    .await;
    assert_eq!(login.0, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(login.1["error"]["code"], "rate_limited");
    let valid = account.current_code();
    let (status, reply) = account.regenerate(&valid).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(reply["error"]["code"], "rate_limited");
    assert!(reply.get("recovery_codes").is_none());
    account.clock.advance(Duration::from_secs(3));
    assert_eq!(account.regenerate(&valid).await.0, StatusCode::OK);
}
