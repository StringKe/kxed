//! `list` 翻页、`copy` 与 `rename` 在内存存储与本机目录上给出同一结果；本机目录按整串 key 的字典序遍历，读够一页即停。

use kxed_plugins::object_store::{ObjectPath, ObjectStoreClient, MAX_LIST_PAGE};

fn local(directory: &tempfile::TempDir) -> ObjectStoreClient {
    ObjectStoreClient::local(directory.path().join("objects")).unwrap()
}

async fn pages_cover_the_prefix_once_in_key_order(stores: &ObjectStoreClient) {
    let keys: Vec<String> = (0..7)
        .map(|index| format!("reports/{}/r{index}.csv", 2020 + index % 3))
        .collect();
    for key in keys.iter().rev() {
        stores
            .put(&ObjectPath::from(key.as_str()), "x")
            .await
            .unwrap();
    }
    stores
        .put(&ObjectPath::from("reportsx/c.csv"), "x")
        .await
        .unwrap();

    let prefix = ObjectPath::from("reports");
    let mut seen = Vec::new();
    let mut after: Option<ObjectPath> = None;
    let mut pages = 0;
    loop {
        let page = stores.list(Some(&prefix), after.as_ref(), 3).await.unwrap();
        pages += 1;
        assert!(page.objects.len() <= 3, "{page:?}");
        seen.extend(page.objects.iter().map(|meta| meta.location.to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    let mut expected = keys.clone();
    expected.sort();
    assert_eq!(seen, expected);
    assert_eq!(pages, 3);

    let whole = stores.list(Some(&prefix), None, 7).await.unwrap();
    assert_eq!(whole.objects.len(), 7);
    assert!(whole.next.is_none(), "an exact fit has no next page");
    let clamped = stores.list(Some(&prefix), None, 0).await.unwrap();
    assert_eq!(clamped.objects.len(), 1);
    assert_eq!(
        clamped.next.map(|next| next.to_string()),
        Some(expected[0].clone())
    );
    let everything = stores.list(None, None, MAX_LIST_PAGE).await.unwrap();
    assert_eq!(everything.objects.len(), 8);
}

async fn keys_of(stores: &ObjectStoreClient, after: Option<&str>, limit: usize) -> Vec<String> {
    let prefix = ObjectPath::from("docs");
    let after = after.map(ObjectPath::from);
    let page = stores
        .list(Some(&prefix), after.as_ref(), limit)
        .await
        .unwrap();
    page.objects
        .iter()
        .map(|meta| meta.location.to_string())
        .collect()
}

/// `.` 与 `-` 排在 `/` 之前：`a.txt` 在目录 `a` 的内容之前，`a0` 在它之后。
async fn names_sort_as_whole_keys(stores: &ObjectStoreClient) {
    let keys = [
        "docs/a-b",
        "docs/a.txt",
        "docs/a/x",
        "docs/a/y/z",
        "docs/a0",
        "docs/b/c",
    ];
    for key in keys.iter().rev() {
        stores.put(&ObjectPath::from(*key), "x").await.unwrap();
    }
    let mut seen = Vec::new();
    let mut after: Option<ObjectPath> = None;
    loop {
        let prefix = ObjectPath::from("docs");
        let page = stores.list(Some(&prefix), after.as_ref(), 2).await.unwrap();
        seen.extend(page.objects.iter().map(|meta| meta.location.to_string()));
        match page.next {
            Some(next) => after = Some(next),
            None => break,
        }
    }
    assert_eq!(seen, keys);
    assert_eq!(keys_of(stores, Some("docs/a/x"), 10).await, keys[3..]);
    assert_eq!(keys_of(stores, Some("docs/a/y"), 1).await, ["docs/a/y/z"]);
    assert_eq!(keys_of(stores, Some("docs/a/zz"), 10).await, keys[4..]);
}

async fn copy_and_rename_move_the_content(stores: &ObjectStoreClient) {
    let draft = ObjectPath::from("drafts/a.txt");
    let archived = ObjectPath::from("archive/a.txt");
    let published = ObjectPath::from("published/a.txt");
    let absent = ObjectPath::from("drafts/absent.txt");
    stores.put(&draft, "v1").await.unwrap();
    stores.put(&archived, "old").await.unwrap();

    stores.copy(&draft, &archived).await.unwrap();
    assert_eq!(stores.get(&archived).await.unwrap().as_ref(), b"v1");
    assert!(stores.exists(&draft).await.unwrap());

    stores.rename(&draft, &published).await.unwrap();
    assert!(!stores.exists(&draft).await.unwrap());
    assert_eq!(stores.get(&published).await.unwrap().as_ref(), b"v1");

    let errors = [
        stores.copy(&absent, &archived).await.unwrap_err(),
        stores.rename(&absent, &published).await.unwrap_err(),
    ];
    for error in errors {
        assert!(error.is_not_found(), "{error}");
    }
    assert_eq!(stores.get(&archived).await.unwrap().as_ref(), b"v1");
}

#[tokio::test]
async fn memory_pages_and_moves_objects() {
    pages_cover_the_prefix_once_in_key_order(&ObjectStoreClient::memory()).await;
    names_sort_as_whole_keys(&ObjectStoreClient::memory()).await;
    copy_and_rename_move_the_content(&ObjectStoreClient::memory()).await;
}

#[tokio::test]
async fn a_local_directory_pages_and_moves_objects_like_memory() {
    let directory = tempfile::tempdir().unwrap();
    pages_cover_the_prefix_once_in_key_order(&local(&directory)).await;
    let directory = tempfile::tempdir().unwrap();
    names_sort_as_whole_keys(&local(&directory)).await;
    let directory = tempfile::tempdir().unwrap();
    copy_and_rename_move_the_content(&local(&directory)).await;
}

/// 读不了的目录排在第一页之后：第一页照常返回，证明列举没有走到它；翻到它时才报错。
#[cfg(unix)]
#[tokio::test]
async fn a_local_directory_stops_reading_once_the_page_is_full() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let stores = local(&directory);
    for key in ["logs/a/1", "logs/a/2", "logs/z/1"] {
        stores.put(&ObjectPath::from(key), "x").await.unwrap();
    }
    let sealed = directory.path().join("objects/logs/z");
    let mode = std::fs::Permissions::from_mode;
    std::fs::set_permissions(&sealed, mode(0o000)).unwrap();
    let enforced = std::fs::read_dir(&sealed).is_err();
    let prefix = ObjectPath::from("logs");
    let first = stores.list(Some(&prefix), None, 1).await;
    let after = ObjectPath::from("logs/a/2");
    let beyond = stores.list(Some(&prefix), Some(&after), 1).await;
    std::fs::set_permissions(&sealed, mode(0o755)).unwrap();

    let first = first.unwrap();
    assert_eq!(first.objects[0].location.to_string(), "logs/a/1");
    assert_eq!(
        first.next.map(|next| next.to_string()).as_deref(),
        Some("logs/a/1")
    );
    if enforced {
        assert!(beyond.is_err(), "{beyond:?}");
    }
}

/// 本机目录的一页在遍历时就地读元数据，与逐个 `head` 给出的大小、修改时间与 ETag 相同，符号链接按目标文件读。
#[cfg(unix)]
#[tokio::test]
async fn a_local_directory_page_carries_the_same_metadata_as_head() {
    let directory = tempfile::tempdir().unwrap();
    let stores = local(&directory);
    stores
        .put(&ObjectPath::from("docs/a.txt"), "alpha")
        .await
        .unwrap();
    stores
        .put(&ObjectPath::from("docs/b/c.txt"), "gamma-gamma")
        .await
        .unwrap();
    let objects = directory.path().join("objects/docs");
    std::os::unix::fs::symlink(objects.join("a.txt"), objects.join("link.txt")).unwrap();

    let page = stores
        .list(Some(&ObjectPath::from("docs")), None, 10)
        .await
        .unwrap();
    let keys: Vec<String> = page
        .objects
        .iter()
        .map(|meta| meta.location.to_string())
        .collect();
    assert_eq!(keys, ["docs/a.txt", "docs/b/c.txt", "docs/link.txt"]);
    for listed in &page.objects {
        let head = stores.head(&listed.location).await.unwrap();
        assert_eq!(*listed, head);
    }
}

/// `new` 接入的存储按无序处理，翻页结果与内存存储相同。
#[tokio::test]
async fn an_injected_store_pages_without_assuming_an_order() {
    let injected = || {
        ObjectStoreClient::new(std::sync::Arc::new(
            kxed_plugins::object_store::object_store::memory::InMemory::new(),
        ))
    };
    pages_cover_the_prefix_once_in_key_order(&injected()).await;
}
