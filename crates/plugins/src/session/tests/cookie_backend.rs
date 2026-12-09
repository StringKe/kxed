use super::support::{body, counter_with_id};
use crate::session::{
    csrf_token, mark_authenticated, persist_until, Session, SessionPlugin, CSRF_HEADER,
};
use axum::body::Body;
use axum::extract::Request;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::http::{Method, StatusCode};
use axum::routing::{get, post};
use axum::Router;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::AppErr;
use kxed_web_site::{SiteCsrfPolicy, SitePolicy, SiteSessionPolicy};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use time::OffsetDateTime;
use tower::ServiceExt;

fn key_b64(byte: u8) -> String {
    let bytes: [u8; 64] =
        std::array::from_fn(|i| byte.wrapping_add((i as u8).wrapping_mul(37)) ^ (i as u8));
    STANDARD.encode(bytes)
}

fn set_cookie_pair(response: &axum::response::Response) -> Option<String> {
    let header = response.headers().get(SET_COOKIE)?.to_str().ok()?;
    Some(header.split(';').next()?.to_owned())
}

fn req_at(method: Method, uri: &str, cookie: Option<&str>) -> Request {
    let mut builder = Request::builder().method(method).uri(uri);
    if let Some(cookie) = cookie {
        builder = builder.header(COOKIE, cookie);
    }
    builder.body(Body::empty()).unwrap()
}

async fn boot_cookie(router: Router) -> RunningPluginHarness {
    PluginHarness::new()
        .config_override("session.backend", "cookie")
        .config_override("app.key", key_b64(11))
        .plugin(SessionPlugin::new())
        .boot_http(router, None)
        .await
        .unwrap()
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
struct FormData {
    email: String,
    password: String,
}

#[tokio::test]
async fn cookie_backend_crud_zero_set_cookie_on_read_and_stateless() {
    let router = Router::new()
        .route("/inc", get(counter_with_id))
        .route(
            "/read",
            get(|session: Session| async move {
                session
                    .get::<u64>("counter")
                    .await
                    .unwrap()
                    .unwrap_or(0)
                    .to_string()
            }),
        )
        .route(
            "/remove",
            get(|session: Session| async move {
                let prev = session.remove::<u64>("counter").await.unwrap();
                format!("{prev:?}")
            }),
        )
        .route("/static", get(|| async { "ok" }));

    let mut running = boot_cookie(router).await;
    let http = running.http().unwrap();

    // 静态路由与未修改 GET 零 Set-Cookie
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/static", None))
        .await
        .unwrap();
    assert!(res.headers().get(SET_COOKIE).is_none());

    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/read", None))
        .await
        .unwrap();
    assert_eq!(body(res.into_body()).await, "0");

    // 写入并往返读取，验证密文不透明
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/inc", None))
        .await
        .unwrap();
    let c1 = set_cookie_pair(&res).expect("write emits Set-Cookie");
    let text = body(res.into_body()).await;
    let (count, id) = text.split_once('|').unwrap();
    assert_eq!(count, "0");
    assert!(!c1.contains("counter") && (id.is_empty() || !c1.contains(id)));

    // 带 Cookie 的只读 GET 零 Set-Cookie
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/read", Some(&c1)))
        .await
        .unwrap();
    assert!(
        res.headers().get(SET_COOKIE).is_none(),
        "unmodified GET must not emit Set-Cookie"
    );
    assert_eq!(body(res.into_body()).await, "1");

    // Stateless 策略跳过会话层且零 Set-Cookie
    let mut stateless_req = req_at(Method::GET, "/static", Some(&c1));
    let policy = SitePolicy {
        session: SiteSessionPolicy::Stateless,
        ..Default::default()
    };
    stateless_req.extensions_mut().insert(Arc::new(policy));
    let res = http.clone().oneshot(stateless_req).await.unwrap();
    assert!(res.headers().get(SET_COOKIE).is_none());

    // remove 生效
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/remove", Some(&c1)))
        .await
        .unwrap();
    let c2 = set_cookie_pair(&res).unwrap();
    assert_eq!(body(res.into_body()).await, "Some(1)");
    let res = http
        .oneshot(req_at(Method::GET, "/read", Some(&c2)))
        .await
        .unwrap();
    assert_eq!(body(res.into_body()).await, "0");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_flash_prg_and_5xx_preserves_flash() {
    let router = Router::new()
        .route(
            "/flash",
            post(|session: Session| async move {
                session.flash("notice", "saved").await.unwrap();
                let form = FormData {
                    email: "a@b.com".into(),
                    password: "secret".into(),
                };
                let err = AppErr::unprocessable("bad").with_field_error("email", "invalid");
                session.flash_input(&form, &err).await.unwrap();
                StatusCode::SEE_OTHER
            }),
        )
        .route(
            "/fail",
            get(|session: Session| async move {
                let _ = session.take_flash::<String>("notice").await.unwrap();
                StatusCode::INTERNAL_SERVER_ERROR
            }),
        )
        .route(
            "/show",
            get(|session: Session| async move {
                let notice = session.take_flash::<String>("notice").await.unwrap();
                let input = session.take_input::<FormData>().await.unwrap();
                format!(
                    "{}|{}",
                    notice.unwrap_or_default(),
                    input
                        .map(|f| format!("{}:{}", f.input.email, f.input.password))
                        .unwrap_or_default()
                )
            }),
        );

    let mut running = boot_cookie(router).await;
    let http = running.http().unwrap();

    let res = http
        .clone()
        .oneshot(req_at(Method::POST, "/flash", None))
        .await
        .unwrap();
    let c1 = set_cookie_pair(&res).unwrap();

    // 5xx 不写回 Set-Cookie，客户端保留原 Cookie 重试仍可读到 Flash
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/fail", Some(&c1)))
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(res.headers().get(SET_COOKIE).is_none());

    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/show", Some(&c1)))
        .await
        .unwrap();
    let c2 = set_cookie_pair(&res).unwrap();
    assert_eq!(body(res.into_body()).await, "saved|a@b.com:");

    // 消费后再次读取为空
    let res = http
        .oneshot(req_at(Method::GET, "/show", Some(&c2)))
        .await
        .unwrap();
    assert_eq!(body(res.into_body()).await, "|");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn cookie_backend_csrf_cycle_id_flush_and_expiry() {
    let router = Router::new()
        .route(
            "/csrf",
            get(|session: Session| async move { csrf_token(&session).await.unwrap() }),
        )
        .route("/submit", post(|| async { "ok" }))
        .route(
            "/cycle",
            post(|session: Session| async move {
                let before = session.id().map(|id| id.to_string()).unwrap_or_default();
                session.insert("user", "alice").await.unwrap();
                session.cycle_id().await.unwrap();
                let after = session.id().map(|id| id.to_string()).unwrap_or_default();
                format!("{before}|{after}")
            }),
        )
        .route(
            "/who",
            get(|session: Session| async move {
                session
                    .get::<String>("user")
                    .await
                    .unwrap()
                    .unwrap_or_default()
            }),
        )
        .route(
            "/logout",
            post(|session: Session| async move {
                session.flush().await.unwrap();
                "bye"
            }),
        )
        .route(
            "/persist",
            post(|session: Session| async move {
                mark_authenticated(&session).await.unwrap();
                let until = OffsetDateTime::now_utc() + time::Duration::days(7);
                persist_until(&session, until).await.unwrap();
                "persisted"
            }),
        );

    let mut running = boot_cookie(router).await;
    let http = running.http().unwrap();

    // CSRF 令牌生成与强校验
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/csrf", None))
        .await
        .unwrap();
    let c1 = set_cookie_pair(&res).unwrap();
    let token = body(res.into_body()).await;

    let mut bad = req_at(Method::POST, "/submit", Some(&c1));
    let mut csrf_policy = SitePolicy::default();
    csrf_policy.security.csrf = SiteCsrfPolicy::SynchronizerToken;
    bad.extensions_mut().insert(Arc::new(csrf_policy.clone()));
    let res = http.clone().oneshot(bad).await.unwrap();
    assert_eq!(res.status(), StatusCode::FORBIDDEN);

    let mut good = req_at(Method::POST, "/submit", Some(&c1));
    good.headers_mut()
        .insert(CSRF_HEADER, token.parse().unwrap());
    good.extensions_mut().insert(Arc::new(csrf_policy));
    let res = http.clone().oneshot(good).await.unwrap();
    assert_eq!(res.status(), StatusCode::OK);

    // cycle_id 换新 ID 但保留数据
    let res = http
        .clone()
        .oneshot(req_at(Method::POST, "/cycle", Some(&c1)))
        .await
        .unwrap();
    let c2 = set_cookie_pair(&res).unwrap();
    let ids = body(res.into_body()).await;
    let (before, after) = ids.split_once('|').unwrap();
    assert_ne!(before, after);
    let res = http
        .clone()
        .oneshot(req_at(Method::GET, "/who", Some(&c2)))
        .await
        .unwrap();
    assert_eq!(body(res.into_body()).await, "alice");

    // persist_until 保留绝对过期时间
    let res = http
        .clone()
        .oneshot(req_at(Method::POST, "/persist", Some(&c2)))
        .await
        .unwrap();
    let header = res.headers()[SET_COOKIE].to_str().unwrap();
    let max_age: i64 = header
        .split(';')
        .find_map(|p| p.trim().strip_prefix("Max-Age="))
        .unwrap()
        .parse()
        .unwrap();
    assert!(max_age > 6 * 86_400, "{header}");

    // flush 清除 Cookie（Max-Age=0）
    let res = http
        .clone()
        .oneshot(req_at(Method::POST, "/logout", Some(&c2)))
        .await
        .unwrap();
    let clear = res.headers()[SET_COOKIE].to_str().unwrap();
    assert!(clear.contains("Max-Age=0"), "{clear}");
    running.shutdown().await.unwrap();
}
