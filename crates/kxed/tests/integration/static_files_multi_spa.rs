//! `static_files.spas[]` 多 SPA 托管（最长前缀、域名分派、308 尾斜杠、不穿透）与伪静态（`clean_urls` + `fallback_extensions`）。

use crate::transport_limits::{http_get, transport_config};
use kxed::prelude::*;
use kxed::serde_json::json;
use std::net::SocketAddr;
use std::path::PathBuf;

fn make_spa_dir(base: &std::path::Path, name: &str, label: &str) -> PathBuf {
    let root = base.join(name);
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(
        root.join("index.html"),
        format!("<!doctype html><h1>{label}</h1>"),
    )
    .unwrap();
    std::fs::write(
        root.join("assets/app.js"),
        format!("console.log('{label}');"),
    )
    .unwrap();
    root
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

async fn http_get_host(addr: SocketAddr, host: &str, path: &str, headers: &str) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(addr).await.expect("connect");
    let request =
        format!("GET {path} HTTP/1.1\r\nHost: {host}\r\n{headers}Connection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.expect("request");
    let mut response = Vec::new();
    let _ = tokio::time::timeout(
        kxed_core::testing::EVENT_LIMIT,
        stream.read_to_end(&mut response),
    )
    .await;
    String::from_utf8_lossy(&response).into_owned()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multi_spa_longest_prefix_isolation_and_trailing_slash_redirect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root_spa = make_spa_dir(dir.path(), "root", "root-spa");
    let admin_spa = make_spa_dir(dir.path(), "admin", "admin-spa");
    let wingo_spa = make_spa_dir(dir.path(), "wingo", "wingo-spa");

    let running = App::new()
        .config(transport_config(&[(
            "static_files.spas",
            json!([
                { "route": "/", "dir": root_spa.display().to_string() },
                { "route": "/admin", "dir": admin_spa.display().to_string() },
                { "route": "/games/wingo", "dir": wingo_spa.display().to_string() }
            ]),
        )]))
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let root_deep = http_get(addr, "/home", "Accept: text/html\r\n").await;
    let admin_deep = http_get(addr, "/admin/users", "Accept: text/html\r\n").await;
    let wingo_slash = http_get(addr, "/games/wingo/", "Accept: text/html\r\n").await;
    let wingo_deep = http_get(addr, "/games/wingo/room/1", "Accept: text/html\r\n").await;
    let wingo_asset = http_get(addr, "/games/wingo/assets/app.js", "").await;
    let wingo_missing_asset = http_get(
        addr,
        "/games/wingo/assets/missing.js",
        "Accept: text/html\r\n",
    )
    .await;
    let wingo_no_slash = http_get(addr, "/games/wingo", "Accept: text/html\r\n").await;
    let wingo_query = http_get(addr, "/games/wingo?tab=hot", "Accept: text/html\r\n").await;
    let wingo_no_html = http_get(addr, "/games/wingo", "Accept: application/json\r\n").await;
    let wingo_api_miss = http_get(addr, "/games/wingo/_rpc/nope", "Accept: text/html\r\n").await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&root_deep), 200, "{root_deep}");
    assert!(root_deep.ends_with("<h1>root-spa</h1>"), "{root_deep}");

    assert_eq!(status(&admin_deep), 200, "{admin_deep}");
    assert!(admin_deep.ends_with("<h1>admin-spa</h1>"), "{admin_deep}");

    assert_eq!(status(&wingo_slash), 200, "{wingo_slash}");
    assert!(wingo_slash.ends_with("<h1>wingo-spa</h1>"), "{wingo_slash}");

    assert_eq!(status(&wingo_deep), 200, "{wingo_deep}");
    assert!(wingo_deep.ends_with("<h1>wingo-spa</h1>"), "{wingo_deep}");

    assert_eq!(status(&wingo_asset), 200, "{wingo_asset}");
    assert_eq!(
        header(&wingo_asset, "cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert!(
        wingo_asset.ends_with("console.log('wingo-spa');"),
        "{wingo_asset}"
    );

    assert_eq!(status(&wingo_missing_asset), 404, "{wingo_missing_asset}");
    assert!(
        !wingo_missing_asset.contains("root-spa") && !wingo_missing_asset.contains("wingo-spa"),
        "{wingo_missing_asset}"
    );
    assert_eq!(status(&wingo_api_miss), 404, "{wingo_api_miss}");
    assert!(!wingo_api_miss.contains("root-spa"), "{wingo_api_miss}");

    assert_eq!(status(&wingo_no_slash), 308, "{wingo_no_slash}");
    assert_eq!(header(&wingo_no_slash, "location"), Some("/games/wingo/"));
    assert_eq!(status(&wingo_query), 308, "{wingo_query}");
    assert_eq!(
        header(&wingo_query, "location"),
        Some("/games/wingo/?tab=hot")
    );
    assert_eq!(status(&wingo_no_html), 404, "{wingo_no_html}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn multi_spa_host_dispatch_isolates_same_route_and_falls_back_to_default_group() {
    let dir = tempfile::tempdir().expect("tempdir");
    let default_spa = make_spa_dir(dir.path(), "default", "default-spa");
    let alpha_spa = make_spa_dir(dir.path(), "alpha", "alpha-spa");
    let beta_spa = make_spa_dir(dir.path(), "beta", "beta-spa");

    let running = App::new()
        .config(transport_config(&[(
            "static_files.spas",
            json!([
                { "route": "/", "dir": default_spa.display().to_string() },
                { "route": "/", "host": "alpha.example.com", "dir": alpha_spa.display().to_string() },
                { "route": "/", "host": "beta.example.com", "dir": beta_spa.display().to_string() }
            ]),
        )]))
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let alpha = http_get_host(addr, "alpha.example.com", "/", "Accept: text/html\r\n").await;
    let beta = http_get_host(
        addr,
        "BETA.EXAMPLE.COM:8080",
        "/page",
        "Accept: text/html\r\n",
    )
    .await;
    let fallback = http_get_host(addr, "other.example.com", "/", "Accept: text/html\r\n").await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&alpha), 200, "{alpha}");
    assert!(alpha.ends_with("<h1>alpha-spa</h1>"), "{alpha}");
    assert_eq!(status(&beta), 200, "{beta}");
    assert!(beta.ends_with("<h1>beta-spa</h1>"), "{beta}");
    assert_eq!(status(&fallback), 200, "{fallback}");
    assert!(fallback.ends_with("<h1>default-spa</h1>"), "{fallback}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn clean_urls_and_fallback_extensions_with_etag_304_and_symlink_confinement() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = make_spa_dir(dir.path(), "site", "main-spa");
    std::fs::create_dir_all(root.join("docs")).unwrap();
    std::fs::write(
        root.join("about.html"),
        "<!doctype html><h1>about-page</h1>",
    )
    .unwrap();
    std::fs::write(
        root.join("docs/index.html"),
        "<!doctype html><h1>docs-index</h1>",
    )
    .unwrap();
    std::fs::write(dir.path().join("secret.html"), "secret-outside").unwrap();
    #[cfg(unix)]
    {
        std::fs::create_dir_all(root.join("evil_dir")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret.html"), root.join("evil.html")).unwrap();
        std::os::unix::fs::symlink(
            dir.path().join("secret.html"),
            root.join("evil_dir/index.html"),
        )
        .unwrap();
    }

    let running = App::new()
        .config(transport_config(&[
            ("static_files.spa.dir", json!(root.display().to_string())),
            ("static_files.spa.clean_urls", json!(true)),
            ("static_files.spa.fallback_extensions", json!([".html"])),
        ]))
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let about = http_get(addr, "/about", "Accept: text/html\r\n").await;
    let about_etag = header(&about, "etag").expect("about etag").to_owned();
    let about_304 = http_get(
        addr,
        "/about",
        &format!("Accept: text/html\r\nIf-None-Match: {about_etag}\r\n"),
    )
    .await;
    let docs_slash = http_get(addr, "/docs/", "Accept: text/html\r\n").await;
    let docs_no_slash = http_get(addr, "/docs", "Accept: text/html\r\n").await;
    let pseudo_html = http_get(addr, "/game/slot-777.html", "Accept: text/html\r\n").await;
    let pseudo_upper = http_get(addr, "/game/slot-777.HTML", "Accept: text/html\r\n").await;
    let pseudo_no_html_accept =
        http_get(addr, "/game/slot-777.html", "Accept: application/json\r\n").await;
    let missing_js = http_get(addr, "/game/slot-777.js", "Accept: text/html\r\n").await;
    #[cfg(unix)]
    let escape_clean_html = http_get(addr, "/evil", "Accept: text/html\r\n").await;
    #[cfg(unix)]
    let escape_clean_dir = http_get(addr, "/evil_dir/", "Accept: text/html\r\n").await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&about), 200, "{about}");
    assert!(about.ends_with("<h1>about-page</h1>"), "{about}");
    assert_eq!(header(&about, "cache-control"), Some("no-cache"));
    assert_eq!(header(&about, "vary"), Some("Accept"));
    assert!(header(&about, "content-security-policy").is_some());
    assert_eq!(status(&about_304), 304, "{about_304}");
    assert_eq!(header(&about_304, "vary"), Some("Accept"));

    assert_eq!(status(&docs_slash), 200, "{docs_slash}");
    assert!(docs_slash.ends_with("<h1>docs-index</h1>"), "{docs_slash}");
    assert_eq!(header(&docs_slash, "cache-control"), Some("no-cache"));
    assert_eq!(header(&docs_slash, "vary"), Some("Accept"));
    assert_eq!(status(&docs_no_slash), 200, "{docs_no_slash}");
    assert!(
        docs_no_slash.ends_with("<h1>docs-index</h1>"),
        "{docs_no_slash}"
    );

    assert_eq!(status(&pseudo_html), 200, "{pseudo_html}");
    assert!(pseudo_html.ends_with("<h1>main-spa</h1>"), "{pseudo_html}");
    assert_eq!(status(&pseudo_upper), 200, "{pseudo_upper}");
    assert!(
        pseudo_upper.ends_with("<h1>main-spa</h1>"),
        "{pseudo_upper}"
    );
    assert_eq!(
        status(&pseudo_no_html_accept),
        404,
        "{pseudo_no_html_accept}"
    );
    assert_eq!(status(&missing_js), 404, "{missing_js}");
    assert!(!missing_js.contains("main-spa"), "{missing_js}");

    #[cfg(unix)]
    {
        assert_eq!(status(&escape_clean_html), 404, "{escape_clean_html}");
        assert!(
            !escape_clean_html.contains("secret-outside")
                && !escape_clean_html.contains("main-spa"),
            "{escape_clean_html}"
        );
        assert_eq!(status(&escape_clean_dir), 404, "{escape_clean_dir}");
        assert!(
            !escape_clean_dir.contains("secret-outside") && !escape_clean_dir.contains("main-spa"),
            "{escape_clean_dir}"
        );
    }
}
