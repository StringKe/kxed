use super::*;
use crate::server::HttpServeConfig;

fn serve(repository: ConfigRepository) -> HttpServeConfig {
    RuntimeConfig::from_repository(repository)
        .unwrap()
        .into_parts()
        .server
        .serve
}

fn rejection(overrides: &[(&str, &str)]) -> String {
    let mut loader = ConfigLoader::testing();
    for (path, value) in overrides {
        loader = loader.with_override(path, *value).unwrap();
    }
    RuntimeConfig::from_repository(loader.load().unwrap())
        .err()
        .unwrap_or_else(|| panic!("{overrides:?} must be rejected"))
        .to_string()
}

#[cfg(any(feature = "compression", feature = "static-files"))]
fn layered(
    file: (&str, &str),
    dotenv: &str,
) -> (tempfile::TempDir, impl Fn(bool) -> ConfigRepository) {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("config")).unwrap();
    std::fs::write(root.path().join("config").join(file.0), file.1).unwrap();
    std::fs::write(root.path().join(".env"), dotenv).unwrap();
    let path = root.path().to_owned();
    let load = move |with_env: bool| {
        ConfigLoader::testing()
            .root(&path)
            .read_files(true)
            .read_dotenv(with_env)
            .load()
            .unwrap()
    };
    (root, load)
}

#[test]
fn compression_and_static_mounts_are_off_by_default() {
    let serve = serve(ConfigLoader::testing().load().unwrap());
    assert!(serve.compression.is_none());
    assert!(serve.static_mounts.is_empty());
    assert!(serve.static_spas.is_empty());
}

#[cfg(feature = "compression")]
#[test]
fn compression_settings_layer_file_and_env() {
    let (_root, load) = layered(
        (
            "server.toml",
            "[http.compression]\nenabled = true\nmin_bytes = 2048\nencodings = [\"gzip\"]\n",
        ),
        "KXED__SERVER__HTTP__COMPRESSION__MIN_BYTES=4096\nKXED__SERVER__HTTP__COMPRESSION__LEVEL=fastest\n",
    );
    let file = serve(load(false))
        .compression
        .expect("compression from file");
    assert_eq!(file.min_bytes, 2048);
    assert!(file.gzip && !file.br && !file.zstd);
    let env = serve(load(true)).compression.expect("compression from env");
    assert_eq!(env.min_bytes, 4096);
    assert_eq!(env.level, crate::server::CompressionLevel::Fastest);
}

#[cfg(feature = "compression")]
#[test]
fn compression_out_of_range_fails_closed_without_echoing_values() {
    for (path, value) in [
        ("server.http.compression.min_bytes", "9"),
        ("server.http.compression.encodings", "deflate-secret"),
        ("server.http.compression.content_types", "bad type-secret"),
    ] {
        let error = rejection(&[("server.http.compression.enabled", "true"), (path, value)]);
        assert!(error.contains("http.compression."), "{path}: {error}");
        assert!(!error.contains(value), "{path}: {error}");
    }
}

#[cfg(not(feature = "compression"))]
#[test]
fn compression_without_the_feature_fails_closed() {
    let error = rejection(&[("server.http.compression.enabled", "true")]);
    assert!(error.contains("feature compression"), "{error}");
}

#[cfg(feature = "static-files")]
#[test]
fn static_mounts_layer_file_and_env() {
    let (_root, load) = layered(
        (
            "static_files.toml",
            "[[mounts]]\nroute = \"/assets\"\ndir = \"/srv/file\"\nprecompressed = [\"br\"]\n",
        ),
        "KXED__STATIC_FILES__MOUNTS__0__ROUTE=/static\nKXED__STATIC_FILES__MOUNTS__0__DIR=/srv/env\nKXED__STATIC_FILES__MOUNTS__0__CACHE_CONTROL=\n",
    );
    let file = serve(load(false)).static_mounts;
    assert_eq!(file.len(), 1);
    assert_eq!(file[0].route, "/assets");
    assert!(file[0].precompressed_br && !file[0].precompressed_gzip);
    assert_eq!(
        file[0].cache_control.as_ref().unwrap(),
        "public, max-age=3600"
    );
    let env = serve(load(true)).static_mounts;
    assert_eq!(env.len(), 1);
    assert_eq!(env[0].route, "/static");
    assert_eq!(env[0].dir, std::path::Path::new("/srv/env"));
    assert!(env[0].cache_control.is_none());
}

#[cfg(feature = "static-files")]
#[test]
fn static_mounts_reject_reserved_duplicate_and_pattern_routes_without_echoing_values() {
    for routes in [
        vec!["/metrics"],
        vec!["/readyz/files"],
        vec!["/"],
        vec!["/assets/"],
        vec!["/files/{name}-secret"],
        vec!["/a/../secret"],
        vec!["/assets", "/assets"],
    ] {
        let error = mounts_rejection(&routes, "public, max-age=60");
        assert!(error.contains("mounts["), "{routes:?}: {error}");
        assert!(!error.contains("secret"), "{routes:?}: {error}");
    }
    let error = mounts_rejection(&["/assets"], "bad\nsecret");
    assert!(error.contains("cache_control"), "{error}");
    assert!(!error.contains("secret"), "{error}");
}

fn mounts_rejection(routes: &[&str], cache_control: &str) -> String {
    let mounts = routes
        .iter()
        .map(|route| serde_json::json!({ "route": route, "dir": "/srv/public", "cache_control": cache_control }))
        .collect::<Vec<_>>();
    let loader = ConfigLoader::testing()
        .with_override("static_files.mounts", mounts)
        .unwrap();
    RuntimeConfig::from_repository(loader.load().unwrap())
        .err()
        .unwrap_or_else(|| panic!("{routes:?} must be rejected"))
        .to_string()
}

#[cfg(not(feature = "static-files"))]
#[test]
fn static_mounts_without_the_feature_fail_closed() {
    let error = mounts_rejection(&["/assets"], "");
    assert!(error.contains("feature static-files"), "{error}");
    let spa_error = rejection(&[("static_files.spa.dir", "/srv/web")]);
    assert!(spa_error.contains("feature static-files"), "{spa_error}");
    let spas_loader = ConfigLoader::testing()
        .with_override(
            "static_files.spas",
            [serde_json::json!({ "route": "/admin", "dir": "/srv/admin" })],
        )
        .unwrap();
    let spas_error = RuntimeConfig::from_repository(spas_loader.load().unwrap())
        .err()
        .unwrap()
        .to_string();
    assert!(spas_error.contains("feature static-files"), "{spas_error}");
}

#[cfg(feature = "static-files")]
#[test]
fn static_spa_layers_defaults_file_and_env() {
    let (_root, load) = layered(
        (
            "static_files.toml",
            "[spa]\ndir = \"/srv/file\"\nindex = \"app.html\"\nimmutable = [\"static/**\", \"*.*.js\", \"static/**\"]\nnavigation_accept_any = true\napi_prefixes = [\"/_rpc\", \"/api\"]\nprecompressed = [\"br\"]\nclean_urls = true\nfallback_extensions = [\".HTML\", \".htm\"]\n",
        ),
        "KXED__STATIC_FILES__SPA__DIR=/srv/env\nKXED__STATIC_FILES__SPA__CSP=\"default-src 'self'\"\n",
    );
    let file_spas = serve(load(false)).static_spas;
    assert_eq!(file_spas.len(), 1);
    let file = &file_spas[0];
    assert_eq!(file.route, "/");
    assert!(file.host.is_none());
    assert_eq!(file.dir, std::path::Path::new("/srv/file"));
    assert_eq!(file.index, std::path::Path::new("app.html"));
    let immutable: Vec<&str> = file.immutable.iter().map(|p| p.as_str()).collect();
    assert_eq!(immutable, vec!["static/**", "*.*.js"]);
    assert!(file.navigation_accept_any);
    assert_eq!(file.api_prefixes, vec!["/_rpc", "/api"]);
    assert!(file.precompressed_br && !file.precompressed_gzip);
    assert!(file.clean_urls);
    assert_eq!(file.fallback_extensions, vec![".html", ".htm"]);
    assert!(
        file.csp
            .to_str()
            .unwrap()
            .contains("frame-ancestors 'none'")
    );

    let env_spas = serve(load(true)).static_spas;
    assert_eq!(env_spas.len(), 1);
    assert_eq!(env_spas[0].dir, std::path::Path::new("/srv/env"));
    assert_eq!(env_spas[0].csp, "default-src 'self'");
}

#[cfg(feature = "static-files")]
#[test]
fn static_spa_rejects_invalid_values_without_echoing_them() {
    for (path, value) in [
        ("static_files.spa.index", "../secret.html"),
        ("static_files.spa.index", "/abs/secret.html"),
        ("static_files.spa.csp", "default-src 'self'\nsecret"),
    ] {
        let error = rejection(&[("static_files.spa.dir", "/srv/web"), (path, value)]);
        assert!(error.contains("spa."), "{path}: {error}");
        assert!(!error.contains("secret"), "{path}: {error}");
    }
    // 入口文件被列为不可变会让客户端一年拿不到新版本，必须启动失败。
    for bad_glob in [
        "../secret/**",
        "/secret/**",
        "secret/[",
        "secret//x",
        "*.html",
    ] {
        let loader = ConfigLoader::testing()
            .with_override("static_files.spa.dir", "/srv/web")
            .unwrap()
            .with_override("static_files.spa.immutable", [bad_glob])
            .unwrap();
        let error = RuntimeConfig::from_repository(loader.load().unwrap())
            .err()
            .unwrap()
            .to_string();
        assert!(error.contains("spa.immutable[0]"), "{bad_glob}: {error}");
        assert!(!error.contains("secret"), "{bad_glob}: {error}");
    }
    for bad_prefix in ["/", "secret", "/secret/", "/a/../secret"] {
        let loader = ConfigLoader::testing()
            .with_override("static_files.spa.dir", "/srv/web")
            .unwrap()
            .with_override("static_files.spa.api_prefixes", [bad_prefix])
            .unwrap();
        let error = RuntimeConfig::from_repository(loader.load().unwrap())
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("spa.api_prefixes[0]"),
            "{bad_prefix}: {error}"
        );
        assert!(!error.contains("secret"), "{bad_prefix}: {error}");
    }
    for bad_ext in [
        "html",
        ".",
        ".js",
        ".CSS",
        ".wasm",
        ".png",
        ".atlas",
        ".skel",
        ".a-b",
        ".toolongextension1",
    ] {
        let loader = ConfigLoader::testing()
            .with_override("static_files.spa.dir", "/srv/web")
            .unwrap()
            .with_override("static_files.spa.fallback_extensions", [bad_ext])
            .unwrap();
        let error = RuntimeConfig::from_repository(loader.load().unwrap())
            .err()
            .unwrap()
            .to_string();
        assert!(
            error.contains("spa.fallback_extensions[0]"),
            "{bad_ext}: {error}"
        );
    }
    let loader = ConfigLoader::testing()
        .with_override("static_files.spa.dir", "/srv/web")
        .unwrap()
        .with_override("static_files.spa.precompressed", ["deflate-secret"])
        .unwrap();
    let error = RuntimeConfig::from_repository(loader.load().unwrap())
        .err()
        .unwrap()
        .to_string();
    assert!(error.contains("spa.precompressed[0]"), "{error}");
    assert!(!error.contains("secret"), "{error}");
}

#[cfg(feature = "static-files")]
#[test]
fn static_spas_normalize_routes_hosts_and_reject_duplicates_or_bad_values() {
    let loader = ConfigLoader::testing()
        .with_override(
            "static_files.spas",
            [
                serde_json::json!({ "route": "/", "dir": "/srv/root" }),
                serde_json::json!({ "route": "/admin/", "dir": "/srv/admin", "clean_urls": true }),
                serde_json::json!({ "route": "/", "host": "App.Example.COM", "dir": "/srv/app", "fallback_extensions": [".HTML"] }),
            ],
        )
        .unwrap();
    let spas = serve(loader.load().unwrap()).static_spas;
    assert_eq!(spas.len(), 3);
    assert_eq!(spas[1].route, "/admin");
    assert!(spas[1].clean_urls);
    assert_eq!(spas[2].host.as_deref(), Some("app.example.com"));
    assert_eq!(spas[2].fallback_extensions, vec![".html"]);

    // static_files.spa 与 static_files.spas[] 同时配置无 host 的 "/" 必须报错。
    let dup_loader = ConfigLoader::testing()
        .with_override("static_files.spa.dir", "/srv/root")
        .unwrap()
        .with_override(
            "static_files.spas",
            [serde_json::json!({ "route": "/", "dir": "/srv/root2" })],
        )
        .unwrap();
    let dup_err = RuntimeConfig::from_repository(dup_loader.load().unwrap())
        .err()
        .unwrap()
        .to_string();
    assert!(dup_err.contains("duplicates (host, route)"), "{dup_err}");

    for bad_entry in [
        serde_json::json!({ "route": "admin", "dir": "/srv/a" }),
        serde_json::json!({ "route": "/a/../secret", "dir": "/srv/a" }),
        serde_json::json!({ "route": "/has space", "dir": "/srv/a" }),
        serde_json::json!({ "route": "/", "host": "https://secret.example", "dir": "/srv/a" }),
        serde_json::json!({ "route": "/", "host": "secret.example/path", "dir": "/srv/a" }),
        serde_json::json!({ "route": "/", "host": "bad host", "dir": "/srv/a" }),
        serde_json::json!({ "route": "/admin", "dir": "" }),
        serde_json::json!({ "route": "/admin", "dir": "/srv/a", "fallback_extensions": [".js"] }),
    ] {
        let loader = ConfigLoader::testing()
            .with_override("static_files.spas", [bad_entry.clone()])
            .unwrap();
        let error = RuntimeConfig::from_repository(loader.load().unwrap())
            .err()
            .unwrap_or_else(|| panic!("{bad_entry} must be rejected"))
            .to_string();
        assert!(error.contains("spas[0]"), "{bad_entry}: {error}");
        assert!(!error.contains("secret"), "{bad_entry}: {error}");
    }
}
