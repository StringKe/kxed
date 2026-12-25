use super::super::config_check_tests::{runtime_with, start_outcome};
use crate::App;
use serde_json::{Value, json};

fn local(overrides: &[(&'static str, Value)]) -> Vec<(&'static str, Value)> {
    let mut all = vec![("server.http.bind", json!("127.0.0.1:0"))];
    all.extend(overrides.iter().cloned());
    all
}

/// 预检与 start 对同一份文件给出同一条错误；预检不绑定端口也能报出。
async fn both_reject(build: fn() -> App, overrides: &[(&'static str, Value)], expected: &str) {
    let overrides = local(overrides);
    let report = build().config(runtime_with(&overrides)).check_config();
    assert!(
        report.errors.iter().any(|error| error.contains(expected)),
        "{expected}: {report}"
    );
    let error = start_outcome(build().config(runtime_with(&overrides)))
        .await
        .unwrap_err();
    assert!(error.contains(expected), "{expected}: {error}");
}

async fn both_accept(build: fn() -> App, overrides: &[(&'static str, Value)]) {
    let overrides = local(overrides);
    let report = build().config(runtime_with(&overrides)).check_config();
    assert!(report.is_ok(), "{report}");
    let started = start_outcome(build().config(runtime_with(&overrides))).await;
    assert!(started.is_ok(), "{started:?}");
}

/// 冲突的登记组合不 panic：预检列出、start 失败，不同方法照常共用路径。
#[tokio::test]
async fn a_conflicting_http_route_is_a_startup_error() {
    use crate::protocol::{get, post};
    fn shorthand() -> App {
        App::new().routes(|router| {
            router.get("/notes", || async { "first" });
            router.post("/notes", || async { "create" });
            router.get("/notes", || async { "second" });
        })
    }
    fn method_router() -> App {
        App::new().routes(|router| {
            router.route("/notes", get(|| async { "first" }));
            router.route("/notes", get(|| async { "second" }));
        })
    }
    fn mixed() -> App {
        App::new().routes(|router| {
            router.get("/notes", || async { "first" });
            router.route(
                "/notes",
                get(|| async { "second" }).post(|| async { "create" }),
            );
        })
    }
    fn parameter_names() -> App {
        App::new().routes(|router| {
            router.get("/notes/{id}", || async { "show" });
            router.put("/notes/{note}", || async { "update" });
        })
    }
    fn merged() -> App {
        App::new()
            .routes(|router| {
                router.get("/notes", || async { "first" });
            })
            .http_router(
                kxed_core::http::Router::new()
                    .route("/notes", kxed_core::http::get(|| async { "second" })),
            )
    }
    fn chained() -> App {
        App::new().routes(|router| {
            router.route(
                "/notes",
                get(|| async { "first" }).get(|| async { "second" }),
            );
        })
    }
    fn distinct() -> App {
        App::new().routes(|router| {
            router.get("/notes", || async { "list" });
            router.route("/notes", post(|| async { "create" }));
            router.get("/notes/{id}", || async { "show" });
            router.put("/notes/{id}", || async { "update" });
        })
    }
    let duplicate_get = "Handler for `GET /notes` already exists";
    both_reject(shorthand, &[], "conflicting HTTP route /notes").await;
    both_reject(shorthand, &[], duplicate_get).await;
    both_reject(method_router, &[], duplicate_get).await;
    both_reject(mixed, &[], "conflicting HTTP route /notes").await;
    both_reject(parameter_names, &[], "conflicting HTTP route /notes/{note}").await;
    both_reject(merged, &[], "conflicting http router").await;
    both_reject(
        chained,
        &[],
        "App::routes panicked: Overlapping method route",
    )
    .await;
    both_accept(distinct, &[]).await;
}

#[cfg(feature = "static-files")]
#[tokio::test]
async fn the_config_check_judges_static_mounts_like_start() {
    fn plain() -> App {
        App::new()
    }
    fn routed() -> App {
        App::new().routes(|router| {
            router.get("/assets", || async { "app route" });
        })
    }
    let missing = tempfile::tempdir().expect("tempdir").path().join("absent");
    let mount = |dir: &std::path::Path| {
        [(
            "static_files.mounts",
            json!([{ "route": "/assets", "dir": dir.display().to_string() }]),
        )]
    };
    both_reject(plain, &mount(&missing), "is not a readable directory").await;
    let present = tempfile::tempdir().expect("tempdir");
    both_reject(
        routed,
        &mount(present.path()),
        "conflicts with an application route",
    )
    .await;
    both_accept(plain, &mount(present.path())).await;
}

#[cfg(feature = "static-files")]
#[tokio::test]
async fn the_config_check_judges_static_spa_like_start() {
    fn plain() -> App {
        App::new()
    }
    fn with_fallback() -> App {
        App::new().routes(|router| {
            router.fallback(|| async { "app fallback" });
        })
    }
    let missing = tempfile::tempdir().expect("tempdir").path().join("absent");
    both_reject(
        plain,
        &[("static_files.spa.dir", json!(missing.display().to_string()))],
        "static_files.spa.dir",
    )
    .await;

    let empty = tempfile::tempdir().expect("tempdir");
    both_reject(
        plain,
        &[(
            "static_files.spa.dir",
            json!(empty.path().display().to_string()),
        )],
        "static_files.spa.index",
    )
    .await;

    let ready = tempfile::tempdir().expect("tempdir");
    std::fs::write(ready.path().join("index.html"), "<html>ok</html>").expect("write index");
    let valid = [(
        "static_files.spa.dir",
        json!(ready.path().display().to_string()),
    )];
    both_reject(
        with_fallback,
        &valid,
        "conflicts with an application fallback",
    )
    .await;
    both_accept(plain, &valid).await;

    let sub = tempfile::tempdir().expect("tempdir");
    std::fs::write(sub.path().join("index.html"), "<html>sub</html>").expect("write sub index");
    both_reject(
        plain,
        &[(
            "static_files.spas",
            json!([
                { "route": "/", "dir": ready.path().display().to_string() },
                { "route": "/", "dir": sub.path().display().to_string() }
            ]),
        )],
        "duplicates (host, route)",
    )
    .await;
    both_reject(
        plain,
        &[(
            "static_files.spas",
            json!([{ "route": "/admin", "dir": sub.path().display().to_string(), "fallback_extensions": [".js"] }]),
        )],
        "cannot use a static asset extension",
    )
    .await;
    both_accept(
        plain,
        &[(
            "static_files.spas",
            json!([
                { "route": "/", "dir": ready.path().display().to_string(), "clean_urls": true },
                { "route": "/admin", "dir": sub.path().display().to_string(), "fallback_extensions": [".html"] }
            ]),
        )],
    )
    .await;
}

#[cfg(any(feature = "tls", feature = "tls-ring"))]
#[tokio::test]
async fn the_config_check_judges_tls_files_like_start() {
    fn plain() -> App {
        App::new()
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let generate =
        || rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).expect("certificate");
    let (served, other) = (generate(), generate());
    let cert = dir.path().join("tls.crt");
    let key = dir.path().join("tls.key");
    let stray = dir.path().join("other.key");
    std::fs::write(&cert, served.cert.pem()).expect("write cert");
    std::fs::write(&key, served.signing_key.serialize_pem()).expect("write key");
    std::fs::write(&stray, other.signing_key.serialize_pem()).expect("write key");
    let tls = |cert: &std::path::Path, key: &std::path::Path| {
        vec![
            ("server.tls.enabled", json!(true)),
            ("server.tls.cert_path", json!(cert.display().to_string())),
            ("server.tls.key_path", json!(key.display().to_string())),
        ]
    };
    let absent = dir.path().join("absent.crt");
    both_reject(plain, &tls(&absent, &key), "server.tls.cert_path").await;
    both_reject(plain, &tls(&cert, &stray), "does not match the certificate").await;
    both_accept(plain, &tls(&cert, &key)).await;
    // 不接公开连接的进程不加载证书，预检与 start 都不读这两个文件。
    let mut background = tls(&absent, &absent);
    background.push(("server.public.enabled", json!(false)));
    both_accept(plain, &background).await;
}
