//! `list` 翻页、`copy` 与 `rename` 在内存存储与本机目录上给出同一结果；本机目录列举无序，翻页靠每页排序保证不漏不重。

use kxed_plugin_object_store::{ObjectPath, ObjectStores, MAX_LIST_PAGE};

fn local(directory: &tempfile::TempDir) -> ObjectStores {
    ObjectStores::local(directory.path().join("objects")).unwrap()
}

async fn pages_cover_the_prefix_once_in_key_order(stores: &ObjectStores) {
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

async fn copy_and_rename_move_the_content(stores: &ObjectStores) {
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
    pages_cover_the_prefix_once_in_key_order(&ObjectStores::memory()).await;
    copy_and_rename_move_the_content(&ObjectStores::memory()).await;
}

#[tokio::test]
async fn a_local_directory_pages_and_moves_objects_like_memory() {
    let directory = tempfile::tempdir().unwrap();
    pages_cover_the_prefix_once_in_key_order(&local(&directory)).await;
    let directory = tempfile::tempdir().unwrap();
    copy_and_rename_move_the_content(&local(&directory)).await;
}

/// `new` 接入的存储按无序处理，翻页结果与内存存储相同。
#[tokio::test]
async fn an_injected_store_pages_without_assuming_an_order() {
    let injected = || {
        ObjectStores::new(std::sync::Arc::new(
            kxed_plugin_object_store::object_store::memory::InMemory::new(),
        ))
    };
    pages_cover_the_prefix_once_in_key_order(&injected()).await;
}
