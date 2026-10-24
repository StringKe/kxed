//! 回收站：列表级放行 `Restore` 才有切换，回收站地址在无权时是 403；空回收站留在表格里且不给新建；
//! 恢复把记录放回列表，批量恢复在写入前逐条重新裁决。

use super::{call, message, update};
use crate::{ListPage, ResourceAccess, ResourceContract, ResourceError, ResourceOperation};
use kxed_livecell_sdui::schema::Schema;
use kxed_livecell_sdui::table::{
    MemoryRecords, RecordPage, RecordSource, Table, TableQuery, TableState,
};
use kxed_livecell_sdui::{LivecellRuntime, MountedPage, TextColumn, TextInput, Viewer};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Shelf {
    active: BTreeMap<u64, String>,
    deleted: BTreeMap<u64, String>,
    access: ResourceAccess,
    no_restore: BTreeSet<u64>,
}

#[derive(Clone, Default)]
struct Bin(Arc<Mutex<Shelf>>);

impl Bin {
    fn new(access: ResourceAccess, active: &[u64], deleted: &[u64]) -> Self {
        let bin = Self::default();
        {
            let mut shelf = bin.shelf();
            shelf.access = access;
            shelf.active = active
                .iter()
                .map(|id| (*id, format!("Item {id}")))
                .collect();
            shelf.deleted = deleted
                .iter()
                .map(|id| (*id, format!("Item {id}")))
                .collect();
        }
        bin
    }

    fn shelf(&self) -> std::sync::MutexGuard<'_, Shelf> {
        self.0.lock().expect("bin shelf")
    }

    fn page(rows: &BTreeMap<u64, String>) -> Vec<Value> {
        rows.iter()
            .map(|(id, title)| json!({"id": id, "title": title}))
            .collect()
    }
}

impl ResourceContract for Bin {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Item".to_owned()
    }

    fn plural_label() -> String {
        "Items".to_owned()
    }

    fn table(state: &TableState) -> Table {
        Table::make(state).column(TextColumn::make("title"))
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title"))
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        let shelf = self.shelf();
        match id {
            Some(id) if shelf.no_restore.contains(id) => Ok(ResourceAccess::all()),
            _ => Ok(shelf.access),
        }
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let rows = Self::page(&self.shelf().active);
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn list_deleted(
        &self,
        _viewer: &Viewer,
        query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let rows = Self::page(&self.shelf().deleted);
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        let title = self.shelf().active.get(id).cloned();
        title
            .map(|title| json!({"id": id, "title": title}))
            .ok_or_else(|| ResourceError::not_found("Item not found"))
    }

    async fn restore(&self, _viewer: &Viewer, id: &u64) -> Result<(), ResourceError> {
        let mut shelf = self.shelf();
        let title = shelf
            .deleted
            .remove(id)
            .ok_or_else(|| ResourceError::not_found("Item not found"))?;
        shelf.active.insert(*id, title);
        Ok(())
    }
}

fn trash_access() -> ResourceAccess {
    ResourceAccess::all().allow(ResourceOperation::Restore)
}

fn runtime(bin: &Bin) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let list = bin.clone();
    runtime
        .page("/items", move || ListPage::make(list.clone()))
        .expect("list route");
    runtime
}

async fn open(bin: &Bin, query: Option<&str>) -> (LivecellRuntime, MountedPage, String) {
    let runtime = runtime(bin);
    let page = runtime
        .mount("/items", query, Viewer::anonymous())
        .await
        .expect("mount list");
    let html = page.html.__rendered().to_string();
    (runtime, page, html)
}

#[tokio::test]
async fn deleted_records_stay_out_of_reach_without_restore_access() {
    let bin = Bin::new(ResourceAccess::all(), &[1], &[2]);
    let (_, _, list) = open(&bin, None).await;
    assert!(list.contains("Item 1"), "{list}");
    assert!(
        !list.contains("trashed=1"),
        "没有 Restore 时不出现回收站切换：{list}"
    );
    let (_, _, trash) = open(&bin, Some("trashed=1")).await;
    assert!(trash.contains("data-status=\"403\""), "{trash}");
    assert!(!trash.contains("Item 2"), "{trash}");
}

#[tokio::test]
async fn an_empty_deleted_list_says_the_trash_is_empty_without_offering_create() {
    let bin = Bin::new(trash_access(), &[1], &[]);
    let (_, _, list) = open(&bin, None).await;
    assert!(list.contains("href=\"/items?trashed=1\""), "{list}");
    assert!(
        list.contains("You can restore it from the trash."),
        "{list}"
    );
    let (_, _, trash) = open(&bin, Some("trashed=1")).await;
    assert!(trash.contains("Deleted Items"), "{trash}");
    assert!(trash.contains("Trash is empty"), "{trash}");
    assert!(
        trash.contains("href=\"/items\""),
        "回收站给出回列表的切换：{trash}"
    );
    assert!(!trash.contains("/items/create"), "{trash}");
    assert!(!trash.contains("Item 1"), "{trash}");
}

/// 列表与回收站的操作列都贴在行尾：窄屏横向滚动时删除与恢复仍在视口里。
#[tokio::test]
async fn list_and_trash_pin_the_row_action_column_to_the_end() {
    let bin = Bin::new(trash_access(), &[1], &[2]);
    for query in [None, Some("trashed=1")] {
        let (_, _, html) = open(&bin, query).await;
        assert!(html.contains("data-overflow=\"auto\""), "{html}");
        let actions = html
            .split("<td")
            .find(|cell| cell.contains("kxed-table-row-actions"))
            .unwrap_or_else(|| panic!("{query:?} has no row actions: {html}"));
        assert!(
            actions.contains("kxed-table-fixed-end"),
            "{query:?}: {html}"
        );
        assert!(actions.contains("width:max-content"), "{query:?}: {html}");
    }
}

#[tokio::test]
async fn restore_puts_the_record_back_on_the_list() {
    let bin = Bin::new(trash_access(), &[1], &[2]);
    let (runtime, page, trash) = open(&bin, Some("trashed=1")).await;
    assert!(
        trash.contains("Item 2") && trash.contains("Restore"),
        "{trash}"
    );
    assert!(
        !trash.contains("/items/2"),
        "已删除的记录没有整行链接：{trash}"
    );
    let restored = runtime
        .handle(
            message(
                &page,
                "restore",
                page.revision,
                vec![],
                vec![call("$resource.restore", vec![json!("2")])],
            ),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    assert!(restored.error.is_none(), "{restored:?}");
    assert!(bin.shelf().deleted.is_empty());
    let (_, _, list) = open(&bin, None).await;
    assert!(list.contains("Item 1") && list.contains("Item 2"), "{list}");
}

#[tokio::test]
async fn bulk_restore_rechecks_every_selected_record_before_writing() {
    let bin = Bin::new(trash_access(), &[], &[2, 3]);
    let (runtime, page, _) = open(&bin, Some("trashed=1")).await;
    bin.shelf().no_restore.insert(3);
    let selected = update("field:$table.items.selected", json!(["2", "3"]));
    let denied = runtime
        .handle(
            message(
                &page,
                "bulk",
                page.revision,
                vec![selected],
                vec![call("$resource.restore", vec![])],
            ),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    assert!(denied.error.is_none(), "{denied:?}");
    let left: Vec<String> = bin.shelf().deleted.values().cloned().collect();
    assert_eq!(left, ["Item 2", "Item 3"], "任一条不放行时整批不恢复");
    bin.shelf().no_restore.clear();
    let selected = update("field:$table.items.selected", json!(["2", "3"]));
    let accepted = runtime
        .handle(
            message(
                &page,
                "bulk-ok",
                denied.revision,
                vec![selected],
                vec![call("$resource.restore", vec![])],
            ),
            &Viewer::anonymous(),
        )
        .await
        .unwrap();
    assert!(accepted.error.is_none(), "{accepted:?}");
    assert!(bin.shelf().deleted.is_empty());
    assert_eq!(bin.shelf().active.len(), 2);
}
