//! `assets.local_dir` 与 `assets.publish_dir` 的交付合同：覆盖来源、hash 重算、
//! 路径安全与原子导出。

use super::super::*;

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let unique = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("kxed-asset-{name}-{}-{unique}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self(dir)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }

    fn write(&self, relative: &str, content: &[u8]) -> std::path::PathBuf {
        let path = self.0.join(relative);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("parent dir");
        std::fs::write(&path, content).expect("write fixture");
        path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn flat_style() -> Assets {
    Assets::default().styles([crate::style!(file: "assets/livecell.css")])
}

#[test]
fn local_override_replaces_content_and_recomputes_the_url_hash() {
    let dir = TempDir::new("override");
    dir.write("livecell.css", b".override{}");
    let embedded = crate::style!(file: "assets/livecell.css").source.content();
    let mut assets = flat_style();

    let report = assets.override_from_dir(dir.path()).expect("override");

    assert_eq!(report.scanned(), 1);
    assert_eq!(report.overridden(), ["livecell.css".to_string()]);
    let fresh = format!("{:016x}", content_hash(".override{}"));
    let stale = format!("{:016x}", content_hash(embedded));
    assert_eq!(
        assets.file(&format!("{fresh}/livecell.css")),
        Some(".override{}")
    );
    assert_eq!(assets.file(&format!("{stale}/livecell.css")), None);
    let rendered = format!("{:?}", assets.head_tags("/_livecell"));
    assert!(rendered.contains(&fresh), "{rendered}");
    assert!(!rendered.contains(&stale), "{rendered}");
}

#[test]
fn missing_local_file_keeps_the_binary_copy() {
    let dir = TempDir::new("absent-file");
    let embedded = crate::style!(file: "assets/livecell.css").source.content();
    let mut assets = flat_style();

    let report = assets.override_from_dir(dir.path()).expect("override");

    assert_eq!(report.scanned(), 1);
    assert!(report.overridden().is_empty());
    let hash = format!("{:016x}", content_hash(embedded));
    assert_eq!(assets.file(&format!("{hash}/livecell.css")), Some(embedded));
}

#[test]
fn nested_logical_paths_resolve_below_the_override_directory() {
    let dir = TempDir::new("nested");
    dir.write("tests/fixtures/plugin.css", b".nested{}");
    let mut assets = Assets::default().styles([crate::style!(file: "tests/fixtures/plugin.css")]);

    let report = assets.override_from_dir(dir.path()).expect("override");

    assert_eq!(
        report.overridden(),
        ["tests/fixtures/plugin.css".to_string()]
    );
    let hash = format!("{:016x}", content_hash(".nested{}"));
    assert_eq!(
        assets.file(&format!("{hash}/tests/fixtures/plugin.css")),
        Some(".nested{}")
    );
}

#[test]
fn override_fails_closed_instead_of_silently_using_the_binary_copy() {
    let dir = TempDir::new("fail-closed");
    let mut absent = flat_style();
    assert!(matches!(
        absent.override_from_dir(&dir.path().join("absent")),
        Err(AssetDirError::Missing { .. })
    ));

    let file = dir.write("plain", b"not a directory");
    let mut not_a_dir = flat_style();
    assert!(matches!(
        not_a_dir.override_from_dir(&file),
        Err(AssetDirError::NotADirectory { .. })
    ));

    dir.write("livecell.css", &[0xff, 0xfe, 0xfd]);
    let mut binary = flat_style();
    assert!(matches!(
        binary.override_from_dir(dir.path()),
        Err(AssetDirError::NotUtf8 { .. })
    ));
}

/// 磁盘查找只用注册表里的 logical path；能逃出目录的 logical path 直接拒绝整次覆盖，
/// URL 里的路径段更是从头到尾不参与拼接。
#[test]
fn traversal_paths_never_reach_the_filesystem() {
    let dir = TempDir::new("traversal");
    dir.write("escape.css", b".escaped{}");
    let inner = dir.path().join("inner");
    std::fs::create_dir_all(&inner).expect("inner dir");

    let mut escaping = Assets::default().styles([Style {
        source: AssetSource::File {
            logical_path: "assets/../escape.css",
            content: ".embedded{}",
        },
    }]);
    assert!(matches!(
        escaping.override_from_dir(&inner),
        Err(AssetDirError::UnsafeLogicalPath { .. })
    ));
    assert!(matches!(
        escaping.publish_to_dir(&inner),
        Err(AssetDirError::UnsafeLogicalPath { .. })
    ));

    let assets = flat_style();
    for request in [
        "../../etc/passwd",
        "0000000000000000/../../etc/passwd",
        "/etc/passwd",
    ] {
        assert_eq!(assets.file(request), None, "{request}");
    }
}

#[test]
fn publish_exports_the_effective_content_under_its_own_hash() {
    let local = TempDir::new("publish-local");
    let published = TempDir::new("publish-out");
    local.write("livecell.css", b".published{}");
    let mut assets = flat_style();
    assets.override_from_dir(local.path()).expect("override");

    let first = assets.publish_to_dir(published.path()).expect("publish");
    let second = assets.publish_to_dir(published.path()).expect("republish");

    let hash = format!("{:016x}", content_hash(".published{}"));
    assert_eq!(first.written(), [format!("{hash}/livecell.css")]);
    assert_eq!(first, second);
    let target = published.path().join(&hash).join("livecell.css");
    assert_eq!(
        std::fs::read_to_string(&target).expect("published file"),
        ".published{}"
    );
    let leftovers: Vec<_> = std::fs::read_dir(published.path().join(&hash))
        .expect("published dir")
        .filter_map(|entry| entry.ok().map(|entry| entry.file_name()))
        .filter(|name| name.to_string_lossy().ends_with(".tmp"))
        .collect();
    assert!(leftovers.is_empty(), "{leftovers:?}");
}

#[test]
fn publish_fails_closed_on_an_unusable_directory() {
    let dir = TempDir::new("publish-fail");
    let assets = flat_style();
    assert!(matches!(
        assets.publish_to_dir(&dir.path().join("absent")),
        Err(AssetDirError::Missing { .. })
    ));
    let file = dir.write("plain", b"not a directory");
    assert!(matches!(
        assets.publish_to_dir(&file),
        Err(AssetDirError::NotADirectory { .. })
    ));
}

/// 覆盖目录只喂已注册资产。多出来的文件不进注册表，因此没有任何 URL 指向它，
/// 把静态目录挂成覆盖目录也不会顺带把整个目录暴露出去。
#[test]
fn an_unregistered_file_in_the_override_directory_is_never_served() {
    let dir = TempDir::new("unregistered");
    dir.write("livecell.css", b".theme{}");
    dir.write("secret.css", b".secret{}");
    let mut assets = flat_style();

    let report = assets.override_from_dir(dir.path()).expect("override");

    assert_eq!(report.overridden(), ["livecell.css".to_string()]);
    let secret = format!("{:016x}", content_hash(".secret{}"));
    assert_eq!(assets.file("secret.css"), None);
    assert_eq!(assets.file(&format!("{secret}/secret.css")), None);
    let theme = format!("{:016x}", content_hash(".theme{}"));
    assert_eq!(
        assets.file(&format!("{theme}/livecell.css")),
        Some(".theme{}")
    );
}

/// 命中的路径不是可读文件时报 Io 而不是当成缺席。静默回落会让运维以为主题已经生效，
/// 而浏览器仍在拿 binary 内嵌的那一份。
#[test]
fn an_unreadable_local_entry_reports_io_instead_of_falling_back() {
    let dir = TempDir::new("unreadable");
    std::fs::create_dir_all(dir.path().join("livecell.css")).expect("directory in place of file");
    let mut assets = flat_style();

    assert!(matches!(
        assets.override_from_dir(dir.path()),
        Err(AssetDirError::Io { .. })
    ));
}

/// 导出的文件名与页面引用的 URL 必须逐段同源：错开一位，浏览器就在静态服务上 404。
#[test]
fn the_published_filename_matches_the_url_the_page_references() {
    let local = TempDir::new("paired-local");
    let published = TempDir::new("paired-out");
    local.write("livecell.css", b".paired{}");
    let mut assets = flat_style();
    assets.override_from_dir(local.path()).expect("override");

    let report = assets.publish_to_dir(published.path()).expect("publish");

    assert_eq!(report.written().len(), 1);
    let rendered = format!("{:?}", assets.head_tags("/_livecell"));
    for entry in report.written() {
        assert!(published.path().join(entry).is_file(), "{entry}");
        assert!(
            rendered.contains(&format!("/_livecell/assets/{entry}")),
            "{rendered}"
        );
    }
}

/// 导出目标写不进去时必须报错。半截的静态目录比完全没有导出更危险：
/// 页面引用的是新 hash，静态服务上却只有旧的那一份。
#[test]
fn publish_reports_an_unwritable_target_instead_of_skipping_it() {
    let published = TempDir::new("publish-blocked");
    let embedded = crate::style!(file: "assets/livecell.css").source.content();
    published.write(&format!("{:016x}", content_hash(embedded)), b"occupied");
    let assets = flat_style();

    assert!(matches!(
        assets.publish_to_dir(published.path()),
        Err(AssetDirError::Io { .. })
    ));
}
