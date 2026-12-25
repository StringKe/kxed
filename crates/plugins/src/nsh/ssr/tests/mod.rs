use super::*;
use crate::nsh::{NshWebConfig, sha256_hex, web};
use axum::body::{Body, to_bytes};
use serde_json::json;
use std::fs;
use tempfile::TempDir;
use tower::ServiceExt;

mod contracts;
mod options;

const APP: &str = r#"
import { element, append, prop, component, text } from "nsh:rt";
import { host, mount } from "nsh";
import { Window } from "nsh/desktop";
function Page() {
  const node = element("text");
  prop(node, "testID", "greeting");
  append(node, text(host.params.message));
  host.post("kx:head", {title: host.params.message, jsonLd: {name: host.params.message}});
  return node;
}
mount(() => component(Window, {id: "main", get children() { return Page; }}));
"#;

const INDEX: &str = r#"<!doctype html><html lang="en"><head><title>test</title></head>
<body><div id="app"></div><noscript>JS</noscript>
<script type="application/json" id="nsh-app">{"base":"/","rust":false}</script></body></html>"#;

fn site(source: &str) -> TempDir {
    site_with(source, INDEX)
}

fn site_with(source: &str, index: &str) -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    let write = |name: &str, data: &str| fs::write(dir.path().join(name), data).unwrap();
    fs::create_dir(dir.path().join("web")).unwrap();
    fs::create_dir(dir.path().join("server")).unwrap();
    let id = sha256_hex(format!("{source}\0{index}").as_bytes());
    let stamp = format!("<meta name=\"kx-nsh-build\" content=\"{id}\">\n</head>");
    write("web/index.html", &index.replace("</head>", &stamp));
    write("web/app.js", "browser");
    write("server/bundle.js", source);
    write("server/build-id", &id);
    dir
}

fn load(dir: &TempDir) -> io::Result<NshSsr> {
    NshSsr::load(dir.path(), "https://site.test", |req| async move {
        let message = match req.uri().path() {
            "/private" => return Err(AppErr::forbidden()),
            "/missing" => return Err(AppErr::not_found()),
            "/unlisted" => {
                return Ok(NshPage::new("未收录", json!({"message": "未收录"}))
                    .status(StatusCode::NOT_FOUND));
            }
            "/stuck" => std::future::pending().await,
            "/sold-out" => {
                return Ok(
                    NshPage::new("已下架", json!({"message": "已下架"})).status(StatusCode::GONE)
                );
            }
            "/" => "A&<script></script>\"",
            _ => "第二页",
        };
        Ok(NshPage::new("默认标题", json!({"message": message})).description(message))
    })
}

async fn get(ssr: &NshSsr, path: &str) -> Response {
    let config = NshWebConfig::static_dir("/", ssr.web_dir());
    web::ssr_router(&config, ssr.clone())
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap()
}

async fn html(response: Response) -> String {
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers()[header::CACHE_CONTROL],
        "private, no-store"
    );
    String::from_utf8(
        to_bytes(response.into_body(), 1024 * 1024)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}

#[tokio::test]
async fn requests_render_isolated_dom_head_and_params() {
    let dir = site(APP);
    let ssr = load(&dir).unwrap();
    let (first, second) = tokio::join!(get(&ssr, "/?ref=private"), get(&ssr, "/notes/2"));
    let first = html(first).await;
    assert!(
        first.contains(r#"<title>A&amp;&lt;script&gt;&lt;/script&gt;&quot;</title>"#),
        "{first}"
    );
    assert!(first.contains(r#"href="https://site.test/""#));
    assert!(!first.contains("ref=private"));
    assert!(first.contains(r#"data-testid="greeting""#));
    assert!(first.contains(r#"A\u0026\u003cscript\u003e\u003c/script\u003e"#));
    assert!(!first.contains("<script></script>"));
    assert!(!first.contains("第二页"));
    let second = html(second).await;
    assert!(second.contains("<title>第二页</title>"));
    assert!(second.contains(">第二页</span>"));
    assert!(!second.contains("A&amp;"));
}

#[tokio::test]
async fn http_errors_and_assets_do_not_render() {
    let dir = site(APP);
    let ssr = load(&dir)
        .unwrap()
        .with_limits(1, Duration::from_secs(2))
        .unwrap();
    let busy = ssr.permits.acquire().await.unwrap();
    // 满载时 loader 不跑：本该 403 的页面也直接 503。
    for (path, status) in [
        ("/private", 503),
        ("/app.js", 200),
        ("/server/bundle.js", 404),
        ("/missing.wasm", 404),
        ("/", 503),
    ] {
        assert_eq!(get(&ssr, path).await.status(), status, "{path}");
    }
    drop(busy);
    for (path, status) in [("/private", 403), ("/missing", 404), ("/", 200)] {
        assert_eq!(get(&ssr, path).await.status(), status, "{path}");
    }
}

#[tokio::test]
async fn a_page_can_render_with_404_or_410() {
    let dir = site(APP);
    let ssr = load(&dir).unwrap();
    for (path, status, message) in [
        ("/unlisted", StatusCode::NOT_FOUND, "未收录"),
        ("/sold-out", StatusCode::GONE, "已下架"),
    ] {
        let response = get(&ssr, path).await;
        assert_eq!(response.status(), status);
        assert_eq!(
            response.headers()[header::CACHE_CONTROL],
            "private, no-store"
        );
        let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
        assert!(String::from_utf8_lossy(&body).contains(&format!(">{message}</span>")));
    }
}

#[test]
#[should_panic(expected = "only accepts 2xx, 404 or 410")]
fn a_page_rejects_redirect_and_server_error_status() {
    let _ = NshPage::new("x", json!({})).status(StatusCode::FOUND);
}

#[tokio::test]
async fn the_render_budget_covers_a_slow_loader() {
    let dir = site(APP);
    let ssr = load(&dir)
        .unwrap()
        .with_limits(1, Duration::from_millis(50))
        .unwrap();
    let response = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, get(&ssr, "/stuck"))
        .await
        .expect("a stuck loader must hit the render budget");
    assert_eq!(response.status(), 504);
    let permit = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, ssr.permits.acquire())
        .await
        .expect("the timed-out loader releases its permit")
        .unwrap();
    drop(permit);
}

#[tokio::test]
async fn expired_render_returns_504_and_releases_capacity() {
    let dir = site(APP);
    let ssr = load(&dir)
        .unwrap()
        .with_limits(1, Duration::from_nanos(1))
        .unwrap();
    assert_eq!(get(&ssr, "/").await.status(), 504);
    let permit = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, ssr.permits.acquire())
        .await
        .unwrap()
        .unwrap();
    drop(permit);
}

#[tokio::test]
async fn the_server_bundle_has_web_crypto_random_values() {
    let source = APP.replace(
        "host.params.message",
        r#"(crypto.randomUUID() + "|" + crypto.getRandomValues(new Uint32Array(2)).join(","))"#,
    );
    let dir = site(&source);
    let ssr = load(&dir).unwrap();
    let read = |page: String| {
        let (_, rest) = page.split_once(r#"data-testid="greeting""#).unwrap();
        let (_, rest) = rest.split_once(r#"class="nsh-run""#).unwrap();
        let (_, rest) = rest.split_once('>').unwrap();
        rest.split_once('<').unwrap().0.to_owned()
    };
    let first = read(html(get(&ssr, "/").await).await);
    let second = read(html(get(&ssr, "/").await).await);
    let (uuid, values) = first.split_once('|').unwrap();
    let groups: Vec<&str> = uuid.split('-').collect();
    assert_eq!(
        groups.iter().map(|g| g.len()).collect::<Vec<_>>(),
        [8, 4, 4, 4, 12]
    );
    assert!(groups[2].starts_with('4'), "v4: {uuid}");
    assert!(
        matches!(groups[3].as_bytes()[0], b'8' | b'9' | b'a' | b'b'),
        "{uuid}"
    );
    assert_eq!(values.split(',').count(), 2, "{first}");
    assert_ne!(first, second, "每次渲染取新的随机字节");

    // 字节池用完就抛错，渲染失败，不退回伪随机。
    let greedy = APP.replace(
        "host.params.message",
        "crypto.getRandomValues(new Uint8Array(8192)).length",
    );
    let dir = site(&greedy);
    assert_eq!(get(&load(&dir).unwrap(), "/").await.status(), 500);
}

#[tokio::test]
async fn bad_application_does_not_produce_a_successful_empty_page() {
    let dir = site("throw Error('private error');");
    let response = get(&load(&dir).unwrap(), "/").await;
    assert_eq!(response.status(), 500);
    let body = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    assert!(!String::from_utf8_lossy(&body).contains("private error"));
}

#[test]
fn rejects_mixed_builds_and_invalid_render_limits() {
    let dir = site(APP);
    assert!(
        load(&dir)
            .unwrap()
            .with_limits(0, Duration::from_secs(1))
            .is_err()
    );
    assert!(load(&dir).unwrap().with_limits(1, Duration::ZERO).is_err());
    fs::write(dir.path().join("server/bundle.js"), "other").unwrap();
    assert!(load(&dir).is_err());
    fs::write(dir.path().join("server/bundle.js"), APP).unwrap();
    fs::write(dir.path().join("server/build-id"), "0".repeat(64)).unwrap();
    assert!(load(&dir).is_err());
}
