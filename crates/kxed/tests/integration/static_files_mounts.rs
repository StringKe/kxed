//! `static_files.mounts`：ETag 与缓存头、条件请求、路径穿越与符号链接逃逸、方法限制和启动 fail-closed。

use crate::transport_limits::{http_get, transport_config};
use kxed::prelude::*;
use kxed::serde_json::{json, Value};
use std::path::Path;

struct Site {
    _dir: tempfile::TempDir,
    root: std::path::PathBuf,
}

fn site() -> Site {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("public");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(root.join("app.css"), "body { color: black; }").unwrap();
    std::fs::write(root.join("docs/index.html"), "<h1>docs</h1>").unwrap();
    std::fs::write(dir.path().join("secret.txt"), "outside the root").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("escape.txt")).unwrap();
        std::os::unix::fs::symlink(root.join("app.css"), root.join("alias.css")).unwrap();
    }
    Site { _dir: dir, root }
}

fn mount(root: &Path, extra: Value) -> Value {
    let mut mount =
        json!({ "route": "/assets", "dir": root.display().to_string(), "index_html": true });
    mount
        .as_object_mut()
        .unwrap()
        .extend(extra.as_object().cloned().unwrap_or_default());
    json!([mount])
}

fn app(mounts: Value) -> App {
    App::new()
        .runtime_config(transport_config(&[("static_files.mounts", mounts)]))
        .routes(|router| {
            router.get("/hello", || async { "world" });
        })
}

fn status(response: &str) -> u16 {
    response.split_whitespace().nth(1).unwrap().parse().unwrap()
}

fn header<'a>(response: &'a str, name: &str) -> Option<&'a str> {
    response.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn files_are_served_with_etag_cache_control_and_conditional_304() {
    let site = site();
    let running = app(mount(&site.root, json!({})))
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let first = http_get(addr, "/assets/app.css", "").await;
    let etag = header(&first, "etag").expect("etag").to_owned();
    let revalidated = http_get(
        addr,
        "/assets/app.css",
        &format!("If-None-Match: {etag}\r\n"),
    )
    .await;
    let index = http_get(addr, "/assets/docs/", "").await;
    let routed = http_get(addr, "/hello", "").await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(status(&first), 200, "{first}");
    assert!(first.ends_with("body { color: black; }"), "{first}");
    assert_eq!(
        header(&first, "cache-control"),
        Some("public, max-age=3600")
    );
    assert!(header(&first, "x-request-id").is_some(), "{first}");
    assert_eq!(status(&revalidated), 304, "{revalidated}");
    assert!(index.ends_with("<h1>docs</h1>"), "{index}");
    assert!(routed.ends_with("world"), "{routed}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn traversal_and_non_read_methods_are_refused() {
    let site = site();
    let running = app(mount(&site.root, json!({})))
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let mut traversal = Vec::new();
    for path in [
        "/assets/../secret.txt",
        "/assets/%2e%2e/secret.txt",
        "/assets/%2e%2e%2fsecret.txt",
    ] {
        traversal.push((path, http_get(addr, path, "").await));
    }
    let url = format!("http://{addr}/assets/app.css");
    let post = reqwest::Client::new().post(url).send().await.expect("POST");
    running.shutdown().await.expect("shutdown");
    for (path, response) in traversal {
        assert!(!response.contains("outside the root"), "{path}: {response}");
        assert_eq!(status(&response), 404, "{path}: {response}");
    }
    assert_eq!(post.status(), 405);
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn symlinks_resolve_only_inside_the_mount_root() {
    let site = site();
    let running = app(mount(&site.root, json!({})))
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();
    let escape = http_get(addr, "/assets/escape.txt", "").await;
    let alias = http_get(addr, "/assets/alias.css", "").await;
    running.shutdown().await.expect("shutdown");
    assert_eq!(status(&escape), 404, "{escape}");
    assert!(!escape.contains("outside the root"), "{escape}");
    assert_eq!(status(&alias), 200, "{alias}");
}

#[tokio::test]
async fn a_missing_directory_fails_start() {
    let error = app(mount(Path::new("/nonexistent/kxed-static"), json!({})))
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(error.contains("static_files.mounts[0].dir"), "{error}");
}

#[tokio::test]
async fn a_mount_over_an_application_route_fails_start() {
    let site = site();
    let error = App::new()
        .runtime_config(transport_config(&[(
            "static_files.mounts",
            mount(&site.root, json!({})),
        )]))
        .routes(|router| {
            router.get("/assets/{*path}", || async { "shadowed" });
        })
        .start()
        .await
        .err()
        .expect("start must fail")
        .to_string();
    assert!(error.contains("static_files.mounts[0].route"), "{error}");
}
