mod pages;

use super::*;
use crate::fly::panel::{Panel, PanelAccess};
use crate::fly::resource::{
    ACTION_SAVE, ActionScope, ActionTarget, AfterCreate, CreatePage, EditPage, EmbeddedRelation,
    ListPage, ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceOperation,
    ViewPage,
};
use crate::sdui::fields::TextInput;
use crate::sdui::table::{Record, RecordPage, TableQuery};
use crate::sdui::{Alert, LivecellRuntime, MountReason, Schema, Viewer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn operator(subject: &str, session: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard("admin")
        .with_tenant("acme")
        .with_auth_session(session)
}

#[test]
fn same_session_takes_once_and_destroys_immediately() {
    let store = ResourceFeedbackStore::new();
    let alice = operator("alice", "sess-1");

    assert!(store.set(&alice, Alert::info("已保存草稿")));
    assert_eq!(store.len(), 1);
    assert!(store.has_pending(&alice));

    let first = store.take(&alice).expect("first take should return alert");
    assert!(first.render_to_string().contains("已保存草稿"));
    assert!(store.is_empty());
    assert!(!store.has_pending(&alice));
    assert!(store.take(&alice).is_none(), "second take must return None");
}

#[test]
fn set_diagnostic_stores_structured_alert_for_single_take() {
    let store = ResourceFeedbackStore::new();
    let alice = operator("alice", "sess-diag");
    let diagnostic = ActionDiagnostic::unhealthy("站点连通性探活失败")
        .status_code(503)
        .latency_ms(412)
        .upstream_error("gateway timeout")
        .suggestion("请确认上游服务状态与出口白名单");

    assert!(store.set_diagnostic(&alice, &diagnostic));
    let html = store
        .take(&alice)
        .expect("diagnostic alert should be taken once")
        .render_to_string();
    assert!(html.contains("站点连通性探活失败"));
    assert!(html.contains("HTTP 503"));
    assert!(html.contains("412 ms"));
    assert!(html.contains("gateway timeout"));
    assert!(html.contains("请确认上游服务状态与出口白名单"));
    assert!(store.take(&alice).is_none());
}

#[test]
fn isolates_across_users_sessions_guards_tenants_impersonators_and_sso() {
    let store = ResourceFeedbackStore::new();
    let alice_s1 = operator("alice", "sess-1");
    assert!(store.set(&alice_s1, Alert::warning("仅当前会话可见")));

    let bob = operator("bob", "sess-1");
    let alice_s2 = operator("alice", "sess-2");
    let alice_other_guard = Viewer::authenticated("alice")
        .with_guard("user")
        .with_tenant("acme")
        .with_auth_session("sess-1");
    let alice_other_tenant = Viewer::authenticated("alice")
        .with_guard("admin")
        .with_tenant("globex")
        .with_auth_session("sess-1");
    let alice_impersonated = alice_s1.clone().with_impersonator("ops-root");
    let alice_sso = Viewer::authenticated("alice")
        .with_guard("admin")
        .with_tenant("acme")
        .with_sso_session_id(Some("sess-1"));

    assert!(store.take(&bob).is_none());
    assert!(store.take(&alice_s2).is_none());
    assert!(store.take(&alice_other_guard).is_none());
    assert!(store.take(&alice_other_tenant).is_none());
    assert!(store.take(&alice_impersonated).is_none());
    assert!(store.take(&alice_sso).is_none());

    let taken = store
        .take(&alice_s1)
        .expect("original session can still take once");
    assert!(taken.render_to_string().contains("仅当前会话可见"));

    assert!(store.set(&alice_sso, Alert::info("SSO 独立会话提示")));
    assert!(store.take(&alice_s1).is_none());
    assert!(
        store
            .take(&alice_sso)
            .expect("sso session takes own feedback")
            .render_to_string()
            .contains("SSO 独立会话提示")
    );
}

#[test]
fn rejects_unscoped_sessionless_viewers_and_allows_fresh_result_scope() {
    let store = ResourceFeedbackStore::new();
    let anonymous = Viewer::anonymous();
    let sessionless = Viewer::authenticated("alice").with_guard("admin");
    let empty_session = Viewer::authenticated("alice").with_auth_session("");

    assert!(!store.set(&anonymous, Alert::info("leak")));
    assert!(!store.set(&sessionless, Alert::info("leak")));
    assert!(!store.set(&empty_session, Alert::info("leak")));
    assert!(store.is_empty());

    let scoped_a = anonymous.with_fresh_result();
    let scoped_b = anonymous.with_fresh_result();
    assert!(store.set(&scoped_a, Alert::warning("仅当前命令结果可见")));
    assert!(store.take(&anonymous).is_none());
    assert!(store.take(&scoped_b).is_none());
    assert!(
        store
            .take(&scoped_a)
            .expect("same result scope can take")
            .render_to_string()
            .contains("仅当前命令结果可见")
    );
}

#[test]
fn ttl_expiration_automatically_destroys_unread_feedback() {
    let store = ResourceFeedbackStore::with_ttl(Duration::from_secs(30));
    let alice = operator("alice", "sess-ttl");
    let t0 = Instant::now();

    assert!(store.set_at(&alice, Alert::info("临时提示"), t0));
    assert_eq!(store.len_at(t0 + Duration::from_secs(29)), 1);

    assert!(
        store
            .take_entry_at(&alice, t0 + Duration::from_secs(30))
            .is_none()
    );
    assert_eq!(store.len_at(t0 + Duration::from_secs(31)), 0);
}

#[test]
fn debug_formatting_redacts_auth_session() {
    let viewer = operator("alice", "raw-session-secret-xyz");
    let key = FeedbackViewerKey::from_viewer(&viewer).expect("valid key");
    let key_debug = format!("{key:?}");
    assert!(key_debug.contains("[REDACTED]"), "{key_debug}");
    assert!(!key_debug.contains("raw-session-secret-xyz"), "{key_debug}");

    let store = ResourceFeedbackStore::new();
    store.set(&viewer, Alert::info("草稿已保存"));
    let store_debug = format!("{store:?}");
    assert!(
        !store_debug.contains("raw-session-secret-xyz"),
        "{store_debug}"
    );
}

#[derive(Clone, Serialize, Deserialize)]
struct ChannelRecord {
    id: u64,
    name: String,
}

#[derive(Clone)]
struct ChildAccountResource {
    records: Arc<Mutex<Vec<ChannelRecord>>>,
    feedback: ResourceFeedbackStore,
}

impl ChildAccountResource {
    fn new() -> Self {
        Self {
            records: Arc::new(Mutex::new(vec![ChannelRecord {
                id: 10,
                name: "Account-10".to_owned(),
            }])),
            feedback: ResourceFeedbackStore::new(),
        }
    }
}

impl ResourceContract for ChildAccountResource {
    type Record = ChannelRecord;
    type Id = u64;

    fn label() -> String {
        "Account".to_owned()
    }

    fn plural_label() -> String {
        "Accounts".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name").required())
    }

    fn feedback(&self) -> Option<&ResourceFeedbackStore> {
        Some(&self.feedback)
    }

    async fn access(
        &self,
        _viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        Ok(ResourceAccess::none().allow(ResourceOperation::List))
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let rows: Vec<Record> = self
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|item| Record::new(item.id.to_string(), Self::record_value(item)))
            .collect();
        let total = rows.len() as u64;
        Ok(RecordPage::new(rows).with_total(total))
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("sync_attr", ActionScope::Page)
                .configure(|action| action.label("Sync Attr")),
        ]
    }

    async fn authorize_action(
        &self,
        _viewer: &Viewer,
        action: &str,
        _id: Option<&Self::Id>,
    ) -> Result<bool, ResourceError> {
        Ok(action == "sync_attr")
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        _target: &ActionTarget<Self::Id>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if action == "sync_attr" {
            self.feedback
                .set(viewer, Alert::warning("子表同步完成，1 条账号待人工补充"));
        }
        Ok(())
    }
}

#[derive(Clone)]
struct ChannelsResource {
    records: Arc<Mutex<Vec<ChannelRecord>>>,
    feedback: ResourceFeedbackStore,
    child: ChildAccountResource,
    mount_warning: Arc<Mutex<Option<String>>>,
    create_feedback: Arc<Mutex<Option<String>>>,
    update_feedback: Arc<Mutex<Option<String>>>,
    fail_update: Arc<AtomicBool>,
    fail_read: Arc<AtomicBool>,
    submitted: Option<Arc<tokio::sync::Barrier>>,
}

impl ChannelsResource {
    fn new() -> Self {
        Self {
            records: Arc::new(Mutex::new(vec![ChannelRecord {
                id: 1,
                name: "Primary".to_owned(),
            }])),
            feedback: ResourceFeedbackStore::new(),
            child: ChildAccountResource::new(),
            mount_warning: Arc::new(Mutex::new(None)),
            create_feedback: Arc::new(Mutex::new(Some(
                "渠道已创建，但部分专属账号尚未就绪".to_owned(),
            ))),
            update_feedback: Arc::new(Mutex::new(Some(
                "已保存草稿，尚未发布，用户端不会更新".to_owned(),
            ))),
            fail_update: Arc::default(),
            fail_read: Arc::default(),
            submitted: None,
        }
    }

    fn set_mount_warning(&self, message: Option<&str>) {
        *self.mount_warning.lock().unwrap() = message.map(str::to_owned);
    }
}

impl ResourceContract for ChannelsResource {
    type Record = ChannelRecord;
    type Id = u64;

    fn label() -> String {
        "Channel".to_owned()
    }

    fn plural_label() -> String {
        "Channels".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name").required())
    }

    fn embedded_relations(&self) -> Vec<EmbeddedRelation<Self::Id>> {
        let child = self.child.clone();
        vec![EmbeddedRelation::new("accounts", "Accounts", move |_| {
            child.clone()
        })]
    }

    fn feedback(&self) -> Option<&ResourceFeedbackStore> {
        Some(&self.feedback)
    }

    async fn mount_form(
        &self,
        viewer: &Viewer,
        _reason: MountReason,
        form: Value,
    ) -> Result<Value, ResourceError> {
        if let Some(warning) = self.mount_warning.lock().unwrap().clone() {
            self.feedback.set(viewer, Alert::warning(warning));
        }
        Ok(form)
    }

    async fn access(
        &self,
        viewer: &Viewer,
        _id: Option<&Self::Id>,
    ) -> Result<ResourceAccess, ResourceError> {
        if viewer.subject() == Some("readonly") {
            return Ok(ResourceAccess::none()
                .allow(ResourceOperation::List)
                .allow(ResourceOperation::View));
        }
        Ok(ResourceAccess::all())
    }

    async fn list(
        &self,
        _viewer: &Viewer,
        _query: &TableQuery,
    ) -> Result<RecordPage, ResourceError> {
        let rows: Vec<Record> = self
            .records
            .lock()
            .unwrap()
            .iter()
            .map(|item| Record::new(item.id.to_string(), Self::record_value(item)))
            .collect();
        let total = rows.len() as u64;
        Ok(RecordPage::new(rows).with_total(total))
    }

    async fn find(&self, _viewer: &Viewer, id: &Self::Id) -> Result<Self::Record, ResourceError> {
        if self.fail_read.swap(false, AtomicOrdering::Relaxed) {
            return Err(ResourceError::failed("Read temporarily unavailable"));
        }
        self.records
            .lock()
            .unwrap()
            .iter()
            .find(|item| item.id == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing channel"))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        let id = {
            let mut records = self.records.lock().unwrap();
            let id = records.len() as u64 + 1;
            let name = data["name"].as_str().unwrap_or("unnamed").to_owned();
            records.push(ChannelRecord { id, name });
            id
        };
        if let Some(message) = self.create_feedback.lock().unwrap().clone() {
            self.feedback
                .set(viewer, Alert::warning(format!("{message} #{id}")));
        }
        if let Some(barrier) = &self.submitted {
            barrier.wait().await;
        }
        Ok(id)
    }

    async fn update(
        &self,
        viewer: &Viewer,
        id: &Self::Id,
        data: &Value,
    ) -> Result<(), ResourceError> {
        if self.fail_update.swap(false, AtomicOrdering::Relaxed) {
            return Err(ResourceError::failed("Upstream write failed"));
        }
        let name = data["name"].as_str().unwrap_or("unnamed").to_owned();
        if let Some(item) = self
            .records
            .lock()
            .unwrap()
            .iter_mut()
            .find(|r| r.id == *id)
        {
            item.name = name;
        }
        if let Some(message) = self.update_feedback.lock().unwrap().clone() {
            self.feedback.set(viewer, Alert::info(message));
        }
        Ok(())
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("provision", ActionScope::Record)
                .configure(|action| action.label("Provision")),
            ResourceAction::new("unpublish", ActionScope::Record)
                .configure(|action| action.label("Unpublish"))
                .success_notification("已下架"),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        _id: Option<&Self::Id>,
    ) -> Result<bool, ResourceError> {
        Ok(matches!(action, "provision" | "unpublish") && viewer.subject() != Some("readonly"))
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<Self::Id>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if action == "provision"
            && let ActionTarget::Record(id) = target
        {
            self.feedback
                .set(viewer, Alert::success(format!("专属账号补齐完成 #{id}")));
            if let Some(barrier) = &self.submitted {
                barrier.wait().await;
            }
        }
        Ok(())
    }
}

fn runtime_for(channels: &ChannelsResource, after_create: AfterCreate) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let list = channels.clone();
    runtime
        .page("/channels", move || ListPage::make(list.clone()))
        .expect("list route");
    let create = channels.clone();
    runtime
        .page("/channels/create", move || {
            CreatePage::make(create.clone()).after_create(after_create)
        })
        .expect("create route");
    let view = channels.clone();
    runtime
        .page("/channels/{id}", move || {
            let relations = view.embedded_relations();
            ViewPage::make(view.clone()).relations(relations)
        })
        .expect("view route");
    let edit = channels.clone();
    runtime
        .page("/channels/{id}/edit", move || EditPage::make(edit.clone()))
        .expect("edit route");
    runtime
}

struct AllowAll;

impl PanelAccess for AllowAll {
    async fn allows(&self, _: &str, _: &Viewer, _: &str) -> Result<bool, String> {
        Ok(true)
    }
}

fn panel_runtime_for(channels: ChannelsResource) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    Panel::new("admin", "/admin", Arc::new(AllowAll))
        .resource(channels)
        .register(&runtime)
        .expect("register panel");
    runtime
}
