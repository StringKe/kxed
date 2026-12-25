use super::*;
use crate::session::{Session, SessionPlugin, csrf_token};
use crate::web_ssr::WebSsrPlugin;
use axum::body::Body;
use axum::http::StatusCode;
use axum::http::header::{COOKIE, SET_COOKIE};
use axum::routing::get;
use kxed_web_site::{SiteCsrfPolicy, SitePolicy};
use std::sync::Arc;

const SSR_JS: &str = r#"
    export async function render(req) {
        const token = req.context.serverOnly?.csrfToken ?? 'none';
        return { status: 200, html: `<p>csrf=${token}</p>` };
    }
"#;

#[tokio::test]
async fn ssr_reads_an_existing_csrf_token_and_mints_one_only_for_synchronizer_token_sites() {
    let dir = make_ssr_dir(SSR_JS);
    let seed = Router::new().route(
        "/api/seed",
        get(|session: Session| async move { csrf_token(&session).await.unwrap() }),
    );
    let mut running = PluginHarness::new()
        .plugin(SessionPlugin::new())
        .plugin(
            WebSsrPlugin::new()
                .with_dir(dir.path())
                .with_origin("https://app.test"),
        )
        .boot_http(seed, None)
        .await
        .expect("boot session and web_ssr");
    let router = running.http().expect("http router");

    let anonymous = get_response(&router, Request::get("/").body(Body::empty()).unwrap()).await;
    assert_eq!(anonymous.status(), StatusCode::OK);
    assert!(anonymous.headers().get(SET_COOKIE).is_none());
    assert!(
        read_body_string(anonymous)
            .await
            .contains("<p>csrf=none</p>")
    );

    let seeded = get_response(
        &router,
        Request::get("/api/seed").body(Body::empty()).unwrap(),
    )
    .await;
    let cookie = seeded.headers()[SET_COOKIE]
        .to_str()
        .unwrap()
        .split(';')
        .next()
        .unwrap()
        .to_owned();
    let token = read_body_string(seeded).await;
    let with_session = get_response(
        &router,
        Request::get("/")
            .header(COOKIE, cookie)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert!(
        read_body_string(with_session)
            .await
            .contains(&format!("<p>csrf={token}</p>"))
    );

    let mut synchronizer = Request::get("/").body(Body::empty()).unwrap();
    synchronizer.extensions_mut().insert(Arc::new(
        SitePolicy::new().with_csrf(SiteCsrfPolicy::SynchronizerToken),
    ));
    let minted = get_response(&router, synchronizer).await;
    assert!(minted.headers().get(SET_COOKIE).is_some());
    let body = read_body_string(minted).await;
    assert!(!body.contains("<p>csrf=none</p>"), "{body}");

    running.shutdown().await.expect("shutdown");
}
