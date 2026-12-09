use super::*;
use std::fs;
use std::path::Path;
use kxed_i18n::Locale;
use std::time::Instant;

fn write_ftl(root: &Path, rel: &str, content: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
    fs::write(path, content).expect("write");
}

async fn wait_until(timeout: Duration, mut predicate: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if predicate() {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    predicate()
}

#[tokio::test]
async fn watcher_reloads_valid_ftl_and_preserves_previous_catalog_on_syntax_error() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_ftl(dir.path(), "en/main.ftl", "greeting = Hello v1\n");
    let catalog = Arc::new(load_dir(dir.path()).expect("initial").build());

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(watch_catalogs_until(
        vec![WatchTarget {
            name: "default".to_owned(),
            dir: dir.path().to_path_buf(),
            catalog: Arc::clone(&catalog),
            bundles: Vec::new(),
        }],
        async move {
            let _ = stop_rx.await;
        },
    ));

    // 稍作等待让 OS watcher 完成注册。
    tokio::time::sleep(Duration::from_millis(100)).await;

    // 1. 合法修改：原子热重载生效。
    write_ftl(dir.path(), "en/main.ftl", "greeting = Hello v2!\n");
    assert!(
        wait_until(Duration::from_secs(3), || {
            catalog.message(&Locale::en(), "greeting") == "Hello v2!"
        })
        .await,
        "catalog should reload to v2"
    );

    // 2. 写入语法错误：保留上一份有效词库（v2），进程不崩溃。
    write_ftl(dir.path(), "en/main.ftl", "broken line without equals\n");
    tokio::time::sleep(Duration::from_millis(350)).await;
    assert_eq!(catalog.message(&Locale::en(), "greeting"), "Hello v2!");

    // 3. 修复语法后继续热重载生效（v3）。
    write_ftl(dir.path(), "en/main.ftl", "greeting = Hello v3!!\n");
    assert!(
        wait_until(Duration::from_secs(3), || {
            catalog.message(&Locale::en(), "greeting") == "Hello v3!!"
        })
        .await,
        "catalog should recover to v3"
    );

    let _ = stop_tx.send(());
    task.await.expect("watcher exited cleanly").expect("ok");
}

#[tokio::test]
async fn watcher_reloads_site_catalog_independently() {
    let global_dir = tempfile::tempdir().expect("global");
    let site_dir = tempfile::tempdir().expect("site");
    write_ftl(global_dir.path(), "en/main.ftl", "title = Global\n");
    write_ftl(site_dir.path(), "en/site.ftl", "banner = Site v1\n");

    let global_catalog = Arc::new(load_dir(global_dir.path()).expect("global").build());
    let site_catalog = Arc::new(load_dir(site_dir.path()).expect("site").build());

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(watch_catalogs_until(
        vec![
            WatchTarget {
                name: "default".to_owned(),
                dir: global_dir.path().to_path_buf(),
                catalog: Arc::clone(&global_catalog),
                bundles: Vec::new(),
            },
            WatchTarget {
                name: "blog".to_owned(),
                dir: site_dir.path().to_path_buf(),
                catalog: Arc::clone(&site_catalog),
                bundles: Vec::new(),
            },
        ],
        async move {
            let _ = stop_rx.await;
        },
    ));

    tokio::time::sleep(Duration::from_millis(100)).await;
    write_ftl(site_dir.path(), "en/site.ftl", "banner = Site v2!\n");
    assert!(
        wait_until(Duration::from_secs(3), || {
            site_catalog.message(&Locale::en(), "banner") == "Site v2!"
        })
        .await,
        "site catalog should reload independently"
    );
    assert_eq!(global_catalog.message(&Locale::en(), "title"), "Global");

    let _ = stop_tx.send(());
    task.await.expect("watcher exited cleanly").expect("ok");
}

#[tokio::test]
async fn watcher_reoverlays_declarative_bundles_after_disk_reload() {
    let dir = tempfile::tempdir().expect("tempdir");
    write_ftl(dir.path(), "en/main.ftl", "greeting = Disk v1\n");
    let bundles = vec![("en".to_owned(), "embedded = Inline only\n".to_owned())];
    let initial = load_dir(dir.path())
        .expect("initial")
        .add_ftl(&bundles[0].0, &bundles[0].1)
        .expect("bundle")
        .build();
    let catalog = Arc::new(initial);
    assert_eq!(catalog.message(&Locale::en(), "greeting"), "Disk v1");
    assert_eq!(catalog.message(&Locale::en(), "embedded"), "Inline only");

    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(watch_catalogs_until(
        vec![WatchTarget {
            name: "default".to_owned(),
            dir: dir.path().to_path_buf(),
            catalog: Arc::clone(&catalog),
            bundles,
        }],
        async move {
            let _ = stop_rx.await;
        },
    ));

    tokio::time::sleep(Duration::from_millis(100)).await;
    write_ftl(dir.path(), "en/main.ftl", "greeting = Disk v2\n");
    assert!(
        wait_until(Duration::from_secs(3), || {
            catalog.message(&Locale::en(), "greeting") == "Disk v2"
        })
        .await,
        "disk key should reload to v2"
    );
    assert_eq!(catalog.message(&Locale::en(), "embedded"), "Inline only");

    let _ = stop_tx.send(());
    task.await.expect("watcher exited cleanly").expect("ok");
}
