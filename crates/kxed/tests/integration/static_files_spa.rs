//! `static_files.spa`：深链接回退、分层缓存、内容哈希 ETag 与 304、符号链接逃逸、预压缩、Security/trusted_hosts 与 AuthPlugin 协作。

use crate::transport_limits::{http_get, transport_config};
use kxed::prelude::*;
use kxed::serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct SpaSite {
    _dir: tempfile::TempDir,
    root: PathBuf,
}

fn spa_site() -> SpaSite {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = dir.path().join("dist");
    std::fs::create_dir_all(root.join("assets")).unwrap();
    std::fs::write(root.join("index.html"), "<!doctype html><h1>spa</h1>").unwrap();
    std::fs::write(root.join("favicon.ico"), "icon-bytes").unwrap();
    std::fs::write(root.join("assets/app-123.js"), "console.log('ok');").unwrap();
    std::fs::write(root.join("assets/app-123.js.br"), b"fake-br-payload").unwrap();
    std::fs::write(dir.path().join("secret.txt"), "outside the root").unwrap();
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("escape.txt")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("secret.txt"), root.join("escape_link"))
            .unwrap();
        std::os::unix::fs::symlink(root.join("favicon.ico"), root.join("alias.ico")).unwrap();
    }
    SpaSite { _dir: dir, root }
}

fn spa_app(root: &Path, extra: &[(&str, Value)]) -> App {
    let mut overrides = vec![("static_files.spa.dir", json!(root.display().to_string()))];
    overrides.extend(extra.iter().cloned());
    App::new()
        .config(transport_config(&overrides))
        .routes(|router| {
            router.get("/api/hello", || async { "hello-api" });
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
async fn spa_fallback_assets_caching_and_api_prefixes() {
    let site = spa_site();
    let running = spa_app(
        &site.root,
        &[("static_files.spa.precompressed", json!(["br"]))],
    )
    .start()
    .await
    .expect("start");
    let addr = running.http_addr();

    let deep = http_get(addr, "/deep/link", "Accept: text/html\r\n").await;
    let root_html = http_get(addr, "/", "Accept: text/html, */*\r\n").await;
    let no_accept = http_get(addr, "/deep/link", "Accept: application/json\r\n").await;
    let asset = http_get(addr, "/assets/app-123.js", "").await;
    let asset_br = http_get(addr, "/assets/app-123.js", "Accept-Encoding: br\r\n").await;
    let missing_asset = http_get(addr, "/assets/missing.js", "Accept: text/html\r\n").await;
    let rpc_miss = http_get(addr, "/_rpc/nope/deep", "Accept: text/html\r\n").await;
    let livecell_miss = http_get(addr, "/_livecell/nope", "Accept: text/html\r\n").await;
    let favicon = http_get(addr, "/favicon.ico", "").await;
    let healthz = http_get(addr, "/healthz", "Accept: text/html\r\n").await;
    let api = http_get(addr, "/api/hello", "Accept: text/html\r\n").await;
    let post_deep = reqwest::Client::new()
        .post(format!("http://{addr}/deep/link"))
        .header("Accept", "text/html")
        .send()
        .await
        .expect("POST");
    let head_deep = reqwest::Client::new()
        .head(format!("http://{addr}/deep/link"))
        .header("Accept", "text/html")
        .send()
        .await
        .expect("HEAD");
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&deep), 200, "{deep}");
    assert!(deep.ends_with("<!doctype html><h1>spa</h1>"), "{deep}");
    assert_eq!(header(&deep, "cache-control"), Some("no-cache"));
    assert!(
        header(&deep, "vary")
            .unwrap()
            .split(',')
            .any(|part| part.trim().eq_ignore_ascii_case("accept")),
        "{deep}"
    );
    assert!(
        header(&deep, "content-security-policy")
            .unwrap()
            .contains("script-src 'self'")
    );

    assert_eq!(status(&root_html), 200, "{root_html}");
    assert_eq!(status(&no_accept), 404, "{no_accept}");
    assert_eq!(post_deep.status(), 404);
    assert_eq!(head_deep.status(), 200);

    assert_eq!(status(&asset), 200, "{asset}");
    assert_eq!(
        header(&asset, "cache-control"),
        Some("public, max-age=31536000, immutable")
    );
    assert_eq!(status(&asset_br), 200, "{asset_br}");
    assert_eq!(header(&asset_br, "content-encoding"), Some("br"));
    assert!(asset_br.ends_with("fake-br-payload"), "{asset_br}");

    assert_eq!(status(&missing_asset), 404, "{missing_asset}");
    assert!(!missing_asset.contains("<h1>spa</h1>"), "{missing_asset}");
    assert_eq!(status(&rpc_miss), 404, "{rpc_miss}");
    assert_eq!(status(&livecell_miss), 404, "{livecell_miss}");

    assert_eq!(status(&favicon), 200, "{favicon}");
    assert_eq!(header(&favicon, "cache-control"), Some("no-cache"));
    assert_eq!(status(&healthz), 200, "{healthz}");
    assert!(healthz.ends_with("ok"), "{healthz}");
    assert_eq!(status(&api), 200, "{api}");
    assert!(api.ends_with("hello-api"), "{api}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn content_hash_etag_matches_across_different_mtimes_and_returns_304() {
    let replica_a = spa_site();
    let replica_b = spa_site();
    let older = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let newer = SystemTime::UNIX_EPOCH + Duration::from_secs(1_750_000_000);
    for file in ["index.html", "favicon.ico"] {
        std::fs::File::options()
            .write(true)
            .open(replica_a.root.join(file))
            .unwrap()
            .set_modified(older)
            .unwrap();
        std::fs::File::options()
            .write(true)
            .open(replica_b.root.join(file))
            .unwrap()
            .set_modified(newer)
            .unwrap();
    }

    let app_a = spa_app(&replica_a.root, &[])
        .start()
        .await
        .expect("start a");
    let resp_a = http_get(app_a.http_addr(), "/deep/link", "Accept: text/html\r\n").await;
    let etag_a = header(&resp_a, "etag").expect("etag a").to_owned();
    let fav_a = http_get(app_a.http_addr(), "/favicon.ico", "").await;
    let fav_etag_a = header(&fav_a, "etag").expect("fav etag a").to_owned();
    app_a.shutdown().await.expect("shutdown a");

    let app_b = spa_app(&replica_b.root, &[])
        .start()
        .await
        .expect("start b");
    let resp_b = http_get(app_b.http_addr(), "/deep/link", "Accept: text/html\r\n").await;
    let etag_b = header(&resp_b, "etag").expect("etag b").to_owned();
    let revalidated = http_get(
        app_b.http_addr(),
        "/deep/link",
        &format!("Accept: text/html\r\nIf-None-Match: {etag_a}\r\n"),
    )
    .await;
    let fav_b = http_get(app_b.http_addr(), "/favicon.ico", "").await;
    let fav_etag_b = header(&fav_b, "etag").expect("fav etag b").to_owned();
    let fav_304 = http_get(
        app_b.http_addr(),
        "/favicon.ico",
        &format!("If-None-Match: {fav_etag_a}\r\n"),
    )
    .await;
    app_b.shutdown().await.expect("shutdown b");

    assert_eq!(etag_a, etag_b);
    assert_eq!(status(&revalidated), 304, "{revalidated}");
    assert_eq!(header(&revalidated, "vary"), Some("Accept"));
    assert_eq!(fav_etag_a, fav_etag_b);
    assert_eq!(status(&fav_304), 304, "{fav_304}");
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spa_blocks_symlink_escape_and_allows_in_root_symlink() {
    let site = spa_site();
    let running = spa_app(&site.root, &[]).start().await.expect("start");
    let addr = running.http_addr();

    let escape_ext = http_get(addr, "/escape.txt", "Accept: text/html\r\n").await;
    let escape_no_ext = http_get(addr, "/escape_link", "Accept: text/html\r\n").await;
    let alias = http_get(addr, "/alias.ico", "").await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&escape_ext), 404, "{escape_ext}");
    assert!(!escape_ext.contains("outside the root"), "{escape_ext}");
    assert_eq!(status(&escape_no_ext), 404, "{escape_no_ext}");
    assert!(
        !escape_no_ext.contains("outside the root"),
        "{escape_no_ext}"
    );
    assert!(!escape_no_ext.contains("<h1>spa</h1>"), "{escape_no_ext}");
    assert_eq!(status(&alias), 200, "{alias}");
}

#[cfg(feature = "auth")]
async fn http_get_host(
    addr: std::net::SocketAddr,
    host: &str,
    path: &str,
    headers: &str,
) -> String {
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

#[cfg(all(feature = "security", feature = "auth"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spa_passes_security_trusted_hosts_and_allows_anonymous_with_auth_plugin() {
    use kxed::plugins::auth::{
        AuthError, AuthPlugin, AuthSessionValidator, MemoryAuthStore, StoredAuthSession,
    };
    use kxed::plugins::security::SecurityPlugin;

    struct Anyone;

    impl AuthSessionValidator for Anyone {
        async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
            Ok(true)
        }
    }

    let site = spa_site();
    let auth = AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Anyone);
    let running = App::new()
        .config(transport_config(&[
            (
                "static_files.spa.dir",
                json!(site.root.display().to_string()),
            ),
            ("security.trusted_hosts", json!(["app.example.com"])),
        ]))
        .plugin(SecurityPlugin::new())
        .plugin(auth)
        .routes(|router| {
            router.get("/api/secret", || async { "secret-data" });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let evil_host_page =
        http_get_host(addr, "evil.example", "/deep/link", "Accept: text/html\r\n").await;
    let evil_host_asset = http_get_host(addr, "evil.example", "/assets/app-123.js", "").await;
    let valid_page = http_get_host(
        addr,
        "app.example.com",
        "/deep/link",
        "Accept: text/html\r\n",
    )
    .await;
    let valid_asset = http_get_host(addr, "app.example.com", "/assets/app-123.js", "").await;
    let secret_api = http_get_host(addr, "app.example.com", "/api/secret", "").await;
    let rpc_miss = http_get_host(
        addr,
        "app.example.com",
        "/_rpc/nope/deep",
        "Accept: text/html\r\n",
    )
    .await;
    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&evil_host_page), 400, "{evil_host_page}");
    assert_eq!(status(&evil_host_asset), 400, "{evil_host_asset}");
    assert_eq!(status(&valid_page), 200, "{valid_page}");
    assert!(header(&valid_page, "x-content-type-options").is_some());
    assert!(
        header(&valid_page, "content-security-policy")
            .unwrap()
            .contains("script-src 'self'")
    );
    assert_eq!(status(&valid_asset), 200, "{valid_asset}");
    assert_eq!(status(&secret_api), 401, "{secret_api}");
    assert!(
        header(&secret_api, "content-security-policy")
            .unwrap()
            .starts_with("default-src 'none'"),
        "{secret_api}"
    );
    assert_eq!(status(&rpc_miss), 404, "{rpc_miss}");
}

#[cfg(all(feature = "auth", feature = "livecell"))]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn spa_with_livecell_hosts_enforces_auth_on_protected_routes_and_keeps_spa_public() {
    use kxed::plugins::auth::{
        AuthError, AuthGuards, AuthPlugin, AuthPrincipal, AuthSessionValidator, LoginOptions,
        MemoryAuthStore, StoredAuthSession,
    };
    use kxed::plugins::livecell::{LiveComponent, LivecellPlugin, RenderCtx, RenderSsr};

    struct Anyone;

    impl AuthSessionValidator for Anyone {
        async fn is_valid(&self, _: &StoredAuthSession) -> Result<bool, AuthError> {
            Ok(true)
        }
    }

    struct AdminPanel;

    impl LiveComponent for AdminPanel {
        fn title(&self) -> Option<String> {
            Some("Admin".to_owned())
        }

        fn render(&self, _: RenderCtx<'_>) -> impl RenderSsr {
            "admin-panel-body"
        }
    }

    let site = spa_site();
    let livecell = LivecellPlugin::new().with_hosts(["admin.example.com"]);
    livecell
        .runtime()
        .page("/panel", || AdminPanel)
        .expect("register admin panel page");
    let auth = AuthPlugin::new().with_store(MemoryAuthStore::new(16).unwrap(), Anyone);
    let running = App::new()
        .config(transport_config(&[(
            "static_files.spa.dir",
            json!(site.root.display().to_string()),
        )]))
        .plugin(auth)
        .plugin(livecell)
        .routes(|router| {
            router.get("/api/secret", || async { "secret-data" });
        })
        .start()
        .await
        .expect("start");
    let addr = running.http_addr();

    let guards = running.require_state::<AuthGuards>().expect("auth guards");
    let issued = guards
        .get("user")
        .expect("default guard")
        .issue_token(AuthPrincipal::new("7"), LoginOptions::default())
        .await
        .expect("issue bearer token");
    let auth_header = format!("Authorization: Bearer {}\r\n", issued.token.expose_secret());

    let anon_api_app = http_get_host(addr, "app.example.com", "/api/secret", "").await;
    let anon_api_admin = http_get_host(addr, "admin.example.com", "/api/secret", "").await;
    let anon_panel =
        http_get_host(addr, "admin.example.com", "/panel", "Accept: text/html\r\n").await;

    let authed_api_app = http_get_host(addr, "app.example.com", "/api/secret", &auth_header).await;
    let authed_api_admin =
        http_get_host(addr, "admin.example.com", "/api/secret", &auth_header).await;
    let authed_panel = http_get_host(
        addr,
        "admin.example.com",
        "/panel",
        &format!("Accept: text/html\r\n{auth_header}"),
    )
    .await;

    let spa_page_app = http_get_host(
        addr,
        "app.example.com",
        "/deep/link",
        "Accept: text/html\r\n",
    )
    .await;
    let spa_asset_app = http_get_host(addr, "app.example.com", "/assets/app-123.js", "").await;
    let spa_page_admin = http_get_host(
        addr,
        "admin.example.com",
        "/deep/link",
        "Accept: text/html\r\n",
    )
    .await;

    running.shutdown().await.expect("shutdown");

    assert_eq!(status(&anon_api_app), 401, "{anon_api_app}");
    assert_eq!(status(&anon_api_admin), 401, "{anon_api_admin}");
    assert_eq!(status(&anon_panel), 401, "{anon_panel}");

    assert_eq!(status(&authed_api_app), 200, "{authed_api_app}");
    assert!(authed_api_app.ends_with("secret-data"), "{authed_api_app}");
    assert_eq!(status(&authed_api_admin), 200, "{authed_api_admin}");
    assert!(
        authed_api_admin.ends_with("secret-data"),
        "{authed_api_admin}"
    );
    assert_eq!(status(&authed_panel), 200, "{authed_panel}");
    assert!(authed_panel.contains("admin-panel-body"), "{authed_panel}");

    assert_eq!(status(&spa_page_app), 200, "{spa_page_app}");
    assert!(spa_page_app.contains("<h1>spa</h1>"), "{spa_page_app}");
    assert_eq!(status(&spa_asset_app), 200, "{spa_asset_app}");
    assert_eq!(status(&spa_page_admin), 200, "{spa_page_admin}");
    assert!(spa_page_admin.contains("<h1>spa</h1>"), "{spa_page_admin}");
}
