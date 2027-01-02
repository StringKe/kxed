//! Spoke 退出连带结束 Hub 会话，以及 Hub 失联时 Spoke 回 503 而不是跳登录页。
//! Mesh 传输换成进程内直连 Hub runtime，其余走真实 HTTP 路由与独立 SQLite 库。

use super::seaorm::PASSWORD;
use super::sso::{b64_key, cookie_pair, csrf_of, send};
use super::sso_multi_db::{boot_seaorm_app, form_encoded};
use crate::livecell::fly::sso_stateless::StatelessSsoRuntime;
use crate::livecell::fly::sso_stateless::hub_logout::HubSessionEnder;
use crate::livecell::fly::sso_stateless::mesh_revocation::{MeshRevocationHook, RevocationVerdict};
use crate::livecell::{FlyAccounts, FlySsoConfig};
use kxed_core::SecretString;
use kxed_core::http::Router;
use kxed_core::http::{StatusCode, header};
use kxed_core::testing::RunningPluginHarness;
use kxed_livecell::fly::account::NewAccount;
use std::sync::Arc;
use tempfile::NamedTempFile;

const MINI: [(header::HeaderName, &str); 2] = [
    (header::ACCEPT, "text/html"),
    (header::HOST, "miniapp.example.com"),
];

struct Pair {
    hub_run: RunningPluginHarness,
    hub: Router,
    mini_run: RunningPluginHarness,
    mini: Router,
    _dbs: (NamedTempFile, NamedTempFile),
}

impl Pair {
    async fn boot() -> Self {
        let hub_db = NamedTempFile::new().unwrap();
        let mini_db = NamedTempFile::new().unwrap();
        let key = SecretString::from(b64_key(91));
        let base = |key: SecretString| {
            FlySsoConfig::enabled()
                .with_stateless(true)
                .with_cookie_name("kxed_sso")
                .with_cookie_domain(".example.com")
                .with_cookie_key(key)
                .with_allowed_redirect_hosts(["miniapp.example.com"])
        };
        let mini_sso = base(key.clone()).with_login_url("https://hub.example.com/account/login");
        let (hub_run, hub) = boot_seaorm_app("hub", 31, &hub_db, base(key), None).await;
        let (mini_run, mini) = boot_seaorm_app("miniapp", 32, &mini_db, mini_sso, None).await;
        hub_run
            .state::<FlyAccounts>()
            .unwrap()
            .admin()
            .unwrap()
            .create_user(NewAccount {
                username: "alice",
                display_name: "Alice Hub",
                password: PASSWORD,
            })
            .await
            .unwrap();
        Self {
            hub_run,
            hub,
            mini_run,
            mini,
            _dbs: (hub_db, mini_db),
        }
    }

    fn runtime(run: &RunningPluginHarness) -> Arc<StatelessSsoRuntime> {
        let accounts = run.state::<FlyAccounts>().unwrap();
        let installed = accounts.installed().unwrap();
        Arc::clone(
            installed
                .stateless_sso
                .as_ref()
                .expect("stateless SSO runtime"),
        )
    }

    /// 在 Hub 登录，返回 Hub 会话 Cookie 与跨应用 SSO Cookie。
    async fn sign_in(&self) -> (String, String) {
        let (_, cookies, _, html) =
            send(&self.hub, "GET", "/account/login", None, &[], String::new()).await;
        let anon = cookie_pair(&cookies, "hub_session").expect("hub_session");
        let body = form_encoded(&[
            ("csrf", &csrf_of(&html)),
            ("username", "alice"),
            ("password", PASSWORD),
        ]);
        let (_, cookies, _, _) =
            send(&self.hub, "POST", "/account/login", Some(&anon), &[], body).await;
        let hub_sess = cookie_pair(&cookies, "hub_session").unwrap_or(anon);
        let sso = cookie_pair(&cookies, "kxed_sso").expect("kxed_sso cookie");
        (hub_sess, sso)
    }

    async fn mini_logout(&self, sso: &str) -> (StatusCode, Vec<String>, String) {
        let (_, cookies, _, html) = send(
            &self.mini,
            "GET",
            "/account/logout",
            Some(sso),
            &MINI,
            String::new(),
        )
        .await;
        let mini_sess = cookie_pair(&cookies, "miniapp_session").expect("miniapp_session");
        let combined = format!("{mini_sess}; {sso}");
        let body = form_encoded(&[("csrf", &csrf_of(&html))]);
        let (s, cookies, _, body) = send(
            &self.mini,
            "POST",
            "/account/logout",
            Some(&combined),
            &MINI,
            body,
        )
        .await;
        (s, cookies, body)
    }

    async fn hub_profile(&self, cookie: &str) -> StatusCode {
        let html = [(header::ACCEPT, "text/html")];
        send(
            &self.hub,
            "GET",
            "/account/profile",
            Some(cookie),
            &html,
            String::new(),
        )
        .await
        .0
    }

    async fn shutdown(mut self) {
        self.mini_run.shutdown().await.unwrap();
        self.hub_run.shutdown().await.unwrap();
    }
}

fn cleared_sso(cookies: &[String]) -> bool {
    cookies
        .iter()
        .any(|c| c.starts_with("kxed_sso=;") && c.to_ascii_lowercase().contains("max-age=0"))
}

#[tokio::test]
async fn spoke_sign_out_ends_the_hub_session_so_the_hub_cannot_sign_the_user_back_in() {
    let pair = Box::pin(Pair::boot()).await;
    let hub_rt = Pair::runtime(&pair.hub_run);
    Pair::runtime(&pair.mini_run).install_hub_session_ender(HubSessionEnder(Arc::new(
        move |ticket| {
            let hub_rt = Arc::clone(&hub_rt);
            Box::pin(async move {
                hub_rt
                    .end_session_from_ticket(&ticket)
                    .await
                    .map_err(|err| err.to_string())
            })
        },
    )));
    let (hub_sess, sso) = pair.sign_in().await;
    assert_eq!(pair.hub_profile(&hub_sess).await, StatusCode::OK);

    let (status, cookies, body) = pair.mini_logout(&sso).await;
    assert_eq!(status, StatusCode::SEE_OTHER, "{body}");
    assert!(cleared_sso(&cookies), "{cookies:?}");

    assert_ne!(
        pair.hub_profile(&hub_sess).await,
        StatusCode::OK,
        "the Hub session must end with the spoke sign-out"
    );
    assert_ne!(
        pair.hub_profile(&sso).await,
        StatusCode::OK,
        "the SSO ticket must no longer open the Hub"
    );
    pair.shutdown().await;
}

#[tokio::test]
async fn spoke_sign_out_without_mesh_says_the_hub_session_is_still_active() {
    let pair = Box::pin(Pair::boot()).await;
    let (hub_sess, sso) = pair.sign_in().await;

    let (status, cookies, body) = pair.mini_logout(&sso).await;
    assert_eq!(status, StatusCode::OK);
    assert!(cleared_sso(&cookies), "{cookies:?}");
    assert!(
        body.contains("https://hub.example.com/account/login"),
        "{body}"
    );
    assert_eq!(
        pair.hub_profile(&hub_sess).await,
        StatusCode::OK,
        "without Mesh the Hub session survives, which is why the page says so"
    );
    pair.shutdown().await;
}

#[tokio::test]
async fn an_unreachable_hub_answers_503_instead_of_bouncing_to_the_hub_login() {
    let pair = Box::pin(Pair::boot()).await;
    let (_, sso) = pair.sign_in().await;
    Pair::runtime(&pair.mini_run).install_mesh_revocation_check(MeshRevocationHook(Arc::new(
        |_| Box::pin(async { RevocationVerdict::Unavailable }),
    )));

    let (status, cookies, loc, _) = send(
        &pair.mini,
        "GET",
        "/admin/work",
        Some(&sso),
        &MINI,
        String::new(),
    )
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{loc:?}");
    assert!(
        !cleared_sso(&cookies),
        "the ticket must survive a Hub outage"
    );
    for page in ["/account/profile", "/account/sessions"] {
        let (status, cookies, loc, _) =
            send(&pair.mini, "GET", page, Some(&sso), &MINI, String::new()).await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{page} {loc:?}");
        assert!(!cleared_sso(&cookies), "{page}");
    }

    let forged = "kxed_sso=not-a-ticket";
    let (status, _, loc, _) = send(
        &pair.mini,
        "GET",
        "/admin/work",
        Some(forged),
        &MINI,
        String::new(),
    )
    .await;
    assert!(status.is_redirection(), "{status}");
    assert!(
        loc.is_some_and(|u| u.starts_with("https://hub.example.com/account/login")),
        "a forged ticket still goes to the Hub login"
    );
    pair.shutdown().await;
}
