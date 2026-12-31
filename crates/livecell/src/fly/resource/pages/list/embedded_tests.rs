use super::ListPage;
use crate::fly::resource::{
    ACTION_DELETE, EmbeddedRelation, PageSlots, ResourceAccess, ResourceContract, ResourceError,
    ResourceOperation, ResourceRoutes, ViewPage,
};
use crate::sdui::{
    LivecellRuntime, MemoryRecords, RecordPage, RecordSource, Schema, Table, TableQuery,
    TableState, TextInput, TextInputColumn, Viewer,
};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
struct ChildItems {
    rows: Arc<Mutex<Vec<Value>>>,
    access: Arc<Mutex<BTreeMap<u64, ResourceAccess>>>,
    inline_edits: Arc<Mutex<Vec<(u64, String, Value)>>>,
    reorders: Arc<Mutex<Vec<Vec<u64>>>>,
}

impl ChildItems {
    fn seeded() -> Self {
        let mut access = BTreeMap::new();
        access.insert(1, ResourceAccess::all());
        access.insert(
            2,
            ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View),
        );
        Self {
            rows: Arc::new(Mutex::new(vec![
                json!({"id": 1, "name": "One"}),
                json!({"id": 2, "name": "Two"}),
            ])),
            access: Arc::new(Mutex::new(access)),
            inline_edits: Arc::new(Mutex::new(Vec::new())),
            reorders: Arc::new(Mutex::new(Vec::new())),
        }
    }
}

impl ResourceContract for ChildItems {
    type Record = Value;
    type Id = u64;

    fn label() -> String {
        "Note".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name"))
    }

    fn should_show_view_row_action() -> bool {
        true
    }

    fn table_for(&self, state: &TableState) -> Table {
        Table::make(state)
            .reorderable()
            .column(TextInputColumn::make("name").label("Name"))
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(&self, _: &Viewer, id: Option<&u64>) -> Result<ResourceAccess, ResourceError> {
        Ok(match id {
            Some(id) => self
                .access
                .lock()
                .unwrap()
                .get(id)
                .copied()
                .unwrap_or_else(ResourceAccess::none),
            None => ResourceAccess::all(),
        })
    }

    async fn list(&self, _: &Viewer, query: &TableQuery) -> Result<RecordPage, ResourceError> {
        let rows = self.rows.lock().unwrap().clone();
        Ok(MemoryRecords::new(rows).load(query).await?)
    }

    async fn find(&self, _: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .iter()
            .find(|r| r["id"].as_u64() == Some(*id))
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing"))
    }

    async fn inline_edit(
        &self,
        _: &Viewer,
        id: &u64,
        col: &str,
        data: &Value,
    ) -> Result<(), ResourceError> {
        self.inline_edits
            .lock()
            .unwrap()
            .push((*id, col.to_owned(), data.clone()));
        Ok(())
    }

    async fn reorder(&self, _: &Viewer, ids: &[u64]) -> Result<(), ResourceError> {
        self.reorders.lock().unwrap().push(ids.to_vec());
        Ok(())
    }

    async fn delete(&self, _: &Viewer, id: &u64) -> Result<(), ResourceError> {
        self.rows
            .lock()
            .unwrap()
            .retain(|r| r["id"].as_u64() != Some(*id));
        Ok(())
    }
}

#[tokio::test]
async fn embedded_relation_isolates_delete_namespace_preserves_relation_query_and_dispatches_inline()
 {
    let parent = ChildItems::seeded();
    let notes = ChildItems::seeded();
    let audit = ChildItems::seeded();

    let standalone = ListPage::make(notes.clone());
    assert_eq!(standalone.embedded_namespace(), None);
    assert_eq!(standalone.delete_action_name(), ACTION_DELETE);

    let embedded = ListPage::make(notes.clone()).with_embedded_namespace("notes");
    assert_eq!(embedded.embedded_namespace(), Some("notes"));
    assert_eq!(embedded.delete_action_name(), "fly_delete:notes");
    assert_eq!(embedded.delete_confirm_key("1"), "fly_delete:notes:1");

    let rt = LivecellRuntime::default();
    let (p_clone, n_clone, a_clone) = (parent.clone(), notes.clone(), audit.clone());
    rt.page("/projects/{id}", move || {
        let (n_rel, a_rel) = (n_clone.clone(), a_clone.clone());
        ViewPage::with_routes(p_clone.clone(), ResourceRoutes::new("/projects"))
            .relation(EmbeddedRelation::with_routes(
                "notes",
                "Notes",
                |owner: &u64| ResourceRoutes::new(format!("/projects/{owner}/notes")),
                move |_| n_rel.clone(),
            ))
            .relation(EmbeddedRelation::new("audit", "Audit", move |_| {
                a_rel.clone()
            }))
    })
    .unwrap();

    let mut view = rt.test("/projects/1", Viewer::anonymous()).await.unwrap();
    let html = view.html();
    assert!(
        html.contains("/projects/1/notes/1/edit?relation=notes"),
        "{html}"
    );

    let wrong_ns = view.call("fly_delete:audit", [json!("1")]).await.unwrap();
    assert!(wrong_ns.error.is_some());
    assert_eq!(notes.rows.lock().unwrap().len(), 2);

    view.set("field:$table.projects-1-notes.$edit.name:1", "Edited Child")
        .sync()
        .await
        .unwrap();
    assert_eq!(notes.inline_edits.lock().unwrap().len(), 1);

    notes
        .access
        .lock()
        .unwrap()
        .insert(2, ResourceAccess::all());
    view.call(
        "$table.projects-1-notes.$reorder",
        [json!(0), json!(1), json!("1")],
    )
    .await
    .unwrap();
    assert_eq!(notes.reorders.lock().unwrap().as_slice(), &[vec![2, 1]]);

    view.call("fly_delete:notes", [json!("2")]).await.unwrap();
    assert_eq!(notes.rows.lock().unwrap().len(), 1);
    assert_eq!(parent.rows.lock().unwrap().len(), 2);
}

/// 单张子表用标题带写明关联名称，不出页签；新建并进工具条，页头不渲染；列少又没有默认隐藏列，不放列设置。
#[tokio::test]
async fn embedded_relation_puts_header_actions_in_the_table_toolbar() {
    let parent = ChildItems::seeded();
    let notes = ChildItems::seeded();
    let rt = LivecellRuntime::default();
    rt.page("/projects/{id}", move || {
        let n_rel = notes.clone();
        ViewPage::with_routes(parent.clone(), ResourceRoutes::new("/projects")).relation(
            EmbeddedRelation::new("notes", "Notes", move |_| n_rel.clone()),
        )
    })
    .unwrap();

    let view = rt.test("/projects/1", Viewer::anonymous()).await.unwrap();
    let html = crate::fly::strip_kx_anchors(view.html());
    let panel = &html[html
        .find("data-kxed-relation-panel=\"notes\"")
        .expect("relation panel")..];
    let heading = format!(
        "<h2 class=\"kxed-view-relation-heading\"><span class=\"kxed-table-heading-icon\" aria-hidden=\"true\">{}</span><span>Notes</span></h2>",
        crate::sdui::icons::table().0
    );
    assert!(panel.contains(&heading), "{panel}");
    assert!(!html.contains("role=\"tablist\""), "{html}");
    assert!(!panel.contains("kxed-resource-page-header"), "{panel}");
    let toolbar = panel
        .find("class=\"kxed-table-toolbar-options\"")
        .expect("table toolbar");
    let create = panel.find("New Note").expect("create link");
    assert!(toolbar < create, "{panel}");
    assert!(!panel.contains("kxed-table-column-toggle"), "{panel}");
}

/// 槽位覆写动作区时，默认动作留在页头并受覆写约束，工具条里不再另放一份。
#[tokio::test]
async fn embedded_relation_action_slots_still_govern_the_default_actions() {
    let render = |slots: fn() -> PageSlots| async move {
        let (parent, notes) = (ChildItems::seeded(), ChildItems::seeded());
        let rt = LivecellRuntime::default();
        rt.page("/projects/{id}", move || {
            let n_rel = notes.clone();
            ViewPage::with_routes(parent.clone(), ResourceRoutes::new("/projects")).relation(
                EmbeddedRelation::configured("notes", "Notes", move |_| {
                    ListPage::make(n_rel.clone()).slots(move |_| slots())
                }),
            )
        })
        .unwrap();
        let view = rt.test("/projects/1", Viewer::anonymous()).await.unwrap();
        view.html().to_owned()
    };

    let hidden = render(|| PageSlots::new().without_actions()).await;
    assert!(!hidden.contains("New Note"), "{hidden}");

    let after = render(|| PageSlots::new().after_actions("Extra note")).await;
    let create = after.find("New Note").expect("create link");
    let extra = after.find("Extra note").expect("slot content");
    assert!(create < extra, "{after}");
    assert_eq!(after.matches("New Note").count(), 1, "{after}");
}

/// 页签里的子表不出 H1，但作者给的说明文字仍显示在页头左侧。
#[tokio::test]
async fn embedded_relation_keeps_the_list_subheading_without_a_second_heading() {
    let parent = ChildItems::seeded();
    let notes = ChildItems::seeded();
    let rt = LivecellRuntime::default();
    rt.page("/projects/{id}", move || {
        let n_rel = notes.clone();
        ViewPage::with_routes(parent.clone(), ResourceRoutes::new("/projects")).relation(
            EmbeddedRelation::configured("notes", "Notes", move |_| {
                ListPage::make(n_rel.clone()).subheading("Notes kept on this project")
            }),
        )
    })
    .unwrap();

    let view = rt.test("/projects/1", Viewer::anonymous()).await.unwrap();
    let html = crate::fly::strip_kx_anchors(view.html());
    assert!(
        html.contains("<p class=\"kxed-resource-page-subheading\">Notes kept on this project</p>"),
        "{html}"
    );
}
