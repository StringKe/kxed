use crate::fly::resource::{
    ACTION_SAVE, ActionScope, ActionTarget, CreatePage, EditPage, EmbeddedRelation, ListPage,
    ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceRoutes, ViewPage,
};
use crate::sdui::table::{
    FilterOption, Record, RecordPage, SelectFilter, Table, TableQuery, TableState, TextColumn,
};
use crate::sdui::{
    Infolist, LivecellRuntime, MountReason, Schema, Select, SelectOption, Stat, TextEntry,
    TextInput, Viewer,
};
use serde_json::{Value, json};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use tokio::sync::Barrier;

#[derive(Clone, Default)]
struct TrackedResource {
    action_auth_calls: Arc<AtomicUsize>,
    row_auth_calls: Arc<AtomicUsize>,
    list_barrier: Option<Arc<Barrier>>,
    edit_barrier: Option<Arc<Barrier>>,
    create_barrier: Option<Arc<Barrier>>,
    view_barrier: Option<Arc<Barrier>>,
}

impl TrackedResource {
    fn reset_counts(&self) {
        self.action_auth_calls.store(0, Ordering::SeqCst);
        self.row_auth_calls.store(0, Ordering::SeqCst);
    }
}

impl ResourceContract for TrackedResource {
    type Id = u64;
    type Record = Value;

    fn label() -> String {
        "Item".to_string()
    }

    fn routes() -> ResourceRoutes {
        ResourceRoutes::new("/items")
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("title").label("Title"))
    }

    fn form_for(&self, scope: crate::fly::FormScope) -> Schema {
        if scope != crate::fly::FormScope::Edit {
            return Self::form();
        }
        let barrier = self.edit_barrier.clone();
        Schema::new()
            .component(TextInput::make("title").label("Title"))
            .component(Select::make("dept").label("Dept").options_async(move |_| {
                let barrier = barrier.clone();
                async move {
                    if let Some(b) = barrier {
                        b.wait().await;
                    }
                    Ok(vec![SelectOption::new("eng", "Eng")])
                }
            }))
    }

    fn table_for(&self, state: &TableState) -> Table {
        let barrier = self.list_barrier.clone();
        Table::make(state)
            .selectable()
            .column(TextColumn::make("title").label("Title"))
            .filter(
                SelectFilter::make("dept")
                    .label("Dept")
                    .options_async(move |_| {
                        let barrier = barrier.clone();
                        async move {
                            if let Some(b) = barrier {
                                b.wait().await;
                            }
                            Ok(vec![FilterOption::plain("eng")])
                        }
                    }),
            )
    }

    fn detail(record: &Value) -> Schema {
        Schema::new().component(
            Infolist::make(record.clone()).entry(TextEntry::make("title").label("Title")),
        )
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("ping", ActionScope::Page),
            ResourceAction::new("touch", ActionScope::Record),
        ]
    }

    fn record_id(record: &Value) -> u64 {
        record["id"].as_u64().unwrap_or(1)
    }

    fn record_value(record: &Value) -> Value {
        record.clone()
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        id: Option<&u64>,
    ) -> Result<ResourceAccess, ResourceError> {
        if id.is_some() {
            self.row_auth_calls.fetch_add(1, Ordering::SeqCst);
        }
        Ok(ResourceAccess::all())
    }

    async fn authorize_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        _id: Option<&u64>,
    ) -> Result<bool, ResourceError> {
        self.action_auth_calls.fetch_add(1, Ordering::SeqCst);
        for barrier in [&self.edit_barrier, &self.create_barrier, &self.view_barrier]
            .into_iter()
            .flatten()
        {
            barrier.wait().await;
        }
        Ok(true)
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        if let Some(b) = &self.list_barrier {
            b.wait().await;
        }
        Ok(RecordPage::new(vec![Record::new(
            "1",
            json!({"id": 1, "title": "One"}),
        )]))
    }

    async fn find(&self, _viewer: &Viewer, id: &u64) -> Result<Value, ResourceError> {
        for barrier in [&self.edit_barrier, &self.view_barrier]
            .into_iter()
            .flatten()
        {
            barrier.wait().await;
        }
        Ok(json!({"id": id, "title": "One", "dept": "eng"}))
    }

    async fn mount_form(
        &self,
        _viewer: &Viewer,
        _reason: MountReason,
        initial: Value,
    ) -> Result<Value, ResourceError> {
        if let Some(b) = &self.create_barrier {
            b.wait().await;
        }
        Ok(initial)
    }

    async fn create(&self, _viewer: &Viewer, _data: &Value) -> Result<u64, ResourceError> {
        Ok(1)
    }

    async fn update(
        &self,
        _viewer: &Viewer,
        _id: &u64,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }

    async fn run_action(
        &self,
        _viewer: &Viewer,
        _action: &str,
        _target: &ActionTarget<u64>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        Ok(())
    }
}

#[tokio::test]
async fn draft_updates_skip_actions_refresh_and_unchanged_table_skips_row_auth() {
    let resource = TrackedResource::default();
    let runtime = LivecellRuntime::default();
    let (r1, r2, r3, r4) = (
        resource.clone(),
        resource.clone(),
        resource.clone(),
        resource.clone(),
    );
    runtime
        .page("/items", move || ListPage::make(r1.clone()))
        .unwrap();
    runtime
        .page("/items/create", move || CreatePage::make(r2.clone()))
        .unwrap();
    runtime
        .page("/items/{id}/edit", move || EditPage::make(r3.clone()))
        .unwrap();
    runtime
        .page("/items/{id}", move || ViewPage::make(r4.clone()))
        .unwrap();
    let viewer = Viewer::authenticated("alice");

    // CreatePage: draft field update skips actions.refresh; Save call runs it.
    let mut create = runtime.test("/items/create", viewer.clone()).await.unwrap();
    resource.reset_counts();
    create
        .set("field:title", json!("Draft"))
        .sync()
        .await
        .unwrap();
    assert_eq!(resource.action_auth_calls.load(Ordering::SeqCst), 0);
    create.call(ACTION_SAVE, []).await.unwrap();
    assert!(resource.action_auth_calls.load(Ordering::SeqCst) > 0);

    // EditPage: draft field update skips actions.refresh; Save call runs it.
    let mut edit = runtime.test("/items/1/edit", viewer.clone()).await.unwrap();
    resource.reset_counts();
    edit.set("field:title", json!("Edited"))
        .sync()
        .await
        .unwrap();
    assert_eq!(resource.action_auth_calls.load(Ordering::SeqCst), 0);
    edit.call(ACTION_SAVE, []).await.unwrap();
    assert!(resource.action_auth_calls.load(Ordering::SeqCst) > 0);

    // ViewPage: non-call update skips actions.refresh; action call runs it.
    let mut view = runtime.test("/items/1", viewer.clone()).await.unwrap();
    resource.reset_counts();
    view.set("field:title", json!("Ignored"))
        .sync()
        .await
        .unwrap();
    assert_eq!(resource.action_auth_calls.load(Ordering::SeqCst), 0);
    view.call("$resource.action.ping", []).await.unwrap();
    assert!(resource.action_auth_calls.load(Ordering::SeqCst) > 0);

    // ListPage: TableEvent::Unchanged (row selection) skips authorize_rows.
    let mut list = runtime.test("/items", viewer).await.unwrap();
    resource.reset_counts();
    list.set("field:$table.items.selected", json!(["1"]))
        .sync()
        .await
        .unwrap();
    assert_eq!(resource.row_auth_calls.load(Ordering::SeqCst), 0);
    assert_eq!(resource.action_auth_calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn mount_and_load_run_independent_queries_concurrently() {
    let viewer = Viewer::authenticated("alice");

    // ListPage::mount: list + async filter options + header summary run concurrently.
    let list_barrier = Arc::new(Barrier::new(3));
    let list_res = TrackedResource {
        list_barrier: Some(list_barrier.clone()),
        ..TrackedResource::default()
    };
    let runtime = LivecellRuntime::default();
    let lb = list_barrier.clone();
    runtime
        .page("/items", move || {
            let lb = lb.clone();
            ListPage::make(list_res.clone()).header_summary(move |_, _, _| {
                let lb = lb.clone();
                async move {
                    lb.wait().await;
                    Ok(vec![Stat::make("Total", "1")])
                }
            })
        })
        .unwrap();
    runtime.test("/items", viewer.clone()).await.unwrap();

    // EditPage::load: (find -> mount_form) + async options + actions.refresh run concurrently.
    let edit_res = TrackedResource {
        edit_barrier: Some(Arc::new(Barrier::new(4))),
        ..TrackedResource::default()
    };
    let runtime = LivecellRuntime::default();
    runtime
        .page("/items/{id}/edit", move || EditPage::make(edit_res.clone()))
        .unwrap();
    runtime.test("/items/1/edit", viewer.clone()).await.unwrap();

    // CreatePage::mount: mount_create_form + actions.refresh run concurrently.
    let create_res = TrackedResource {
        create_barrier: Some(Arc::new(Barrier::new(2))),
        ..TrackedResource::default()
    };
    let runtime = LivecellRuntime::default();
    runtime
        .page("/items/create", move || {
            CreatePage::make(create_res.clone())
        })
        .unwrap();
    runtime.test("/items/create", viewer.clone()).await.unwrap();

    // ViewPage::load + EmbeddedRelationsState::refresh_badges concurrency & order.
    let view_res = TrackedResource {
        view_barrier: Some(Arc::new(Barrier::new(3))),
        ..TrackedResource::default()
    };
    let badge_barrier = Arc::new(Barrier::new(2));
    let runtime = LivecellRuntime::default();
    runtime
        .page("/items/{id}", move || {
            let b1 = badge_barrier.clone();
            let b2 = badge_barrier.clone();
            ViewPage::make(view_res.clone())
                .relation(
                    EmbeddedRelation::new("first", "First", |_| TrackedResource::default())
                        .badge_count(move |_, _| {
                            let b1 = b1.clone();
                            async move {
                                b1.wait().await;
                                Some(11)
                            }
                        }),
                )
                .relation(
                    EmbeddedRelation::new("second", "Second", |_| TrackedResource::default())
                        .badge_count(move |_, _| {
                            let b2 = b2.clone();
                            async move {
                                b2.wait().await;
                                Some(22)
                            }
                        }),
                )
        })
        .unwrap();
    let page = runtime.test("/items/1", viewer).await.unwrap();
    let html = page.html();
    let pos_first = html.find("data-kxed-relation-badge=\"first\"").unwrap();
    let pos_second = html.find("data-kxed-relation-badge=\"second\"").unwrap();
    assert!(pos_first < pos_second);
    assert!(html.contains(">11<") && html.contains(">22<"));
}
