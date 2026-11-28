use super::*;
use crate::runtime::HttpServeConfig;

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
}

#[cfg(feature = "compression")]
#[test]
fn compression_settings_layer_file_and_env() {
    let (_root, load) = layered(
        ("server.toml", "[http.compression]\nenabled = true\nmin_bytes = 2048\nencodings = [\"gzip\"]\n"),
        "KXED__SERVER__HTTP__COMPRESSION__MIN_BYTES=4096\nKXED__SERVER__HTTP__COMPRESSION__LEVEL=fastest\n",
    );
    let file = serve(load(false))
        .compression
        .expect("compression from file");
    assert_eq!(file.min_bytes, 2048);
    assert!(file.gzip && !file.br && !file.zstd);
    let env = serve(load(true)).compression.expect("compression from env");
    assert_eq!(env.min_bytes, 4096);
    assert_eq!(env.level, crate::runtime::CompressionLevel::Fastest);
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
        ("static_files.toml", "[[mounts]]\nroute = \"/assets\"\ndir = \"/srv/file\"\nprecompressed = [\"br\"]\n"),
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
}
