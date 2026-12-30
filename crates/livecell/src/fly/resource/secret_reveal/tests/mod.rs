mod pages;

use super::*;
use crate::fly::resource::{
    ACTION_SAVE, ActionScope, ActionTarget, AfterCreate, CreatePage, EditPage, ListPage,
    ResourceAccess, ResourceAction, ResourceContract, ResourceError, ResourceOperation, ViewPage,
};
use crate::sdui::fields::TextInput;
use crate::sdui::table::{Record, RecordPage, TableQuery};
use crate::sdui::{Language, LivecellRuntime, RenderCtx, Schema, Viewer};
use kxed_view::RenderSsrExt;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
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
    let store = SecretRevealStore::new();
    let alice = operator("alice", "sess-1");

    assert!(store.put(&alice, OneTimeSecret::new("kx_live_alpha_123")));
    assert_eq!(store.len(), 1);

    let first = store.take(&alice).expect("first take should return secret");
    assert_eq!(first.expose(), "kx_live_alpha_123");
    assert!(store.is_empty());

    assert!(store.take(&alice).is_none(), "second take must return None");
}

#[test]
fn isolates_across_users_sessions_guards_tenants_and_impersonators() {
    let store = SecretRevealStore::new();
    let alice_s1 = operator("alice", "sess-1");
    assert!(store.put(&alice_s1, OneTimeSecret::new("hmac_secret_999")));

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

    assert!(store.take(&bob).is_none());
    assert!(store.take(&alice_s2).is_none());
    assert!(store.take(&alice_other_guard).is_none());
    assert!(store.take(&alice_other_tenant).is_none());
    assert!(store.take(&alice_impersonated).is_none());

    // 越权探测不会破坏原操作者的待回显条目。
    let revealed = store
        .take(&alice_s1)
        .expect("original session can still take once");
    assert_eq!(revealed.expose(), "hmac_secret_999");
}

#[test]
fn rejects_anonymous_readonly_and_sessionless_viewers() {
    let store = SecretRevealStore::new();
    let anonymous = Viewer::anonymous().with_guard("admin");
    let sessionless_readonly = Viewer::authenticated("viewer-ro")
        .with_guard("admin")
        .with_tenant("acme");
    let empty_session = Viewer::authenticated("viewer-ro")
        .with_guard("admin")
        .with_auth_session("");
    let valid = operator("alice", "sess-valid");

    assert!(!store.put(&anonymous, OneTimeSecret::new("secret-a")));
    assert!(!store.put(&sessionless_readonly, OneTimeSecret::new("secret-b")));
    assert!(!store.put(&empty_session, OneTimeSecret::new("secret-c")));
    assert!(!store.put(&valid, OneTimeSecret::new("")));
    assert!(store.is_empty());

    assert!(store.put(&valid, OneTimeSecret::new("secret-valid")));
    assert!(store.take(&anonymous).is_none());
    assert!(store.take(&sessionless_readonly).is_none());
    assert!(store.take(&empty_session).is_none());
    assert_eq!(store.take(&valid).unwrap().expose(), "secret-valid");
}

#[test]
fn ttl_expiration_automatically_destroys_unread_secret() {
    let store = SecretRevealStore::with_ttl(Duration::from_secs(30));
    let alice = operator("alice", "sess-ttl");
    let t0 = Instant::now();

    assert!(store.put_at(&alice, OneTimeSecret::new("kx_ttl_secret"), t0));
    assert_eq!(store.len_at(t0 + Duration::from_secs(29)), 1);

    assert!(
        store
            .take_at(&alice, t0 + Duration::from_secs(30))
            .is_none()
    );
    assert_eq!(store.len_at(t0 + Duration::from_secs(31)), 0);
}

#[test]
fn debug_formatting_redacts_secret_and_auth_session() {
    let secret = OneTimeSecret::new("super_secret_plaintext_token_42")
        .title("New Token")
        .label("API Token");
    let secret_debug = format!("{secret:?}");
    assert!(secret_debug.contains("[REDACTED]"), "{secret_debug}");
    assert!(
        !secret_debug.contains("super_secret_plaintext_token_42"),
        "{secret_debug}"
    );

    let viewer = operator("alice", "raw-session-token-xyz");
    let key = SecretViewerKey::from_viewer(&viewer).expect("valid viewer key");
    let key_debug = format!("{key:?}");
    assert!(key_debug.contains("[REDACTED]"), "{key_debug}");
    assert!(!key_debug.contains("raw-session-token-xyz"), "{key_debug}");

    let store = SecretRevealStore::new();
    store.put(&viewer, secret);
    let store_debug = format!("{store:?}");
    assert!(
        !store_debug.contains("super_secret_plaintext_token_42"),
        "{store_debug}"
    );
    assert!(
        !store_debug.contains("raw-session-token-xyz"),
        "{store_debug}"
    );
}

#[test]
fn html_render_includes_warning_copy_button_dismiss_and_localized_copy() {
    let secret = OneTimeSecret::new("kx_tok_0123456789").label("API Token");
    let card = SecretReveal::new(&secret).dismiss_action(ACTION_DISMISS_SECRET);

    let zh_lang = Language::parse("zh-CN").expect("zh-CN");
    let zh_ctx = RenderCtx::new("secret-test", 0).with_locale(zh_lang.locale(), None);
    let view = card.render(zh_ctx);
    let rendered = view.render_with_assets();
    assert_eq!(view.render_with_assets(), rendered);
    let (zh_html, assets) = rendered;
    assert!(!assets.is_empty());
    assert!(zh_html.contains("kxed-secret-reveal"), "{zh_html}");
    assert!(zh_html.contains("仅展示一次"), "{zh_html}");
    assert!(zh_html.contains("API Token"), "{zh_html}");
    assert!(
        zh_html.contains("data-livecell-copy=\"kx_tok_0123456789\""),
        "{zh_html}"
    );
    assert!(
        zh_html.contains(&format!("data-livecell-click=\"{ACTION_DISMISS_SECRET}\"")),
        "{zh_html}"
    );
    assert!(!zh_html.contains("onclick="), "{zh_html}");
    assert!(!zh_html.contains("navigator.clipboard"), "{zh_html}");

    let en_lang = Language::parse("en").expect("en");
    let en_ctx = RenderCtx::new("secret-test", 0).with_locale(en_lang.locale(), None);
    let en_html = card.render(en_ctx).render_to_string();
    assert!(en_html.contains("Copy this secret now"), "{en_html}");
    assert!(en_html.contains("Shown only once."), "{en_html}");
    assert!(en_html.contains("Copy secret"), "{en_html}");
    assert!(en_html.contains("I have saved it"), "{en_html}");

    let hi_lang = Language::parse("hi").expect("hi");
    let hi_ctx = RenderCtx::new("secret-test", 0).with_locale(hi_lang.locale(), None);
    let hi_html = card.render(hi_ctx).render_to_string();
    assert!(hi_html.contains("इस गुप्त मान को अभी कॉपी करें"), "{hi_html}");
    assert!(hi_html.contains("केवल एक बार दिखाया जाता है"), "{hi_html}");
}

fn render_reveal(secret: &OneTimeSecret, action: Option<&str>) -> String {
    let mut reveal = SecretReveal::new(secret);
    if let Some(action) = action {
        reveal = reveal.dismiss_action(action);
    }
    let language = Language::parse("en").expect("en");
    let ctx = RenderCtx::new("secret-test", 0).with_locale(language.locale(), None);
    let html = reveal.render(ctx).render_to_string();
    crate::sdui::csp_subset::assert_csp_subset(&html);
    html
}

#[test]
fn modal_form_is_a_locked_dialog_while_the_default_stays_an_inline_card() {
    let secret = OneTimeSecret::new("ABC234")
        .title("Access code")
        .warning("Tell it to staff only.")
        .label("Open https://example.com/i")
        .copy_label("Copy code")
        .dismiss_label("Copied");

    assert!(!secret.is_modal());
    let card = render_reveal(&secret, Some(ACTION_DISMISS_SECRET));
    assert!(
        card.starts_with(
            "<section class=\"kxed-secret-reveal\" role=\"status\" aria-live=\"polite\" data-kxed-secret-reveal=\"once\">"
        ),
        "{card}"
    );
    assert!(card.ends_with("</section>"), "{card}");
    for absent in ["kxed-modal", "x-data=\"kxedDisclosure", "secret-length"] {
        assert!(!card.contains(absent), "{absent}: {card}");
    }

    let secret = secret.modal();
    assert!(secret.is_modal());
    let dialog = render_reveal(&secret, Some(ACTION_DISMISS_SECRET));
    for expected in [
        "x-data=\"kxedDisclosure({openOnMount: true})\"",
        "data-kxed-backdrop-close=\"false\"",
        "data-kxed-escape-close=\"false\"",
        "data-kxed-overlay-size=\"lg\"",
        "role=\"dialog\"",
        "aria-modal=\"true\"",
        "aria-label=\"Access code\"",
        "x-on:keydown.tab=\"trap($event)\"",
        "data-kxed-secret-length=\"short\"",
        "data-livecell-copy=\"ABC234\"",
        "aria-label=\"Copy code\"",
        "Tell it to staff only.",
        "Open https://example.com/i",
        "data-livecell-click=\"$resource.dismiss_secret\"",
    ] {
        assert!(dialog.contains(expected), "{expected}: {dialog}");
    }
    for absent in [
        "escape($event)",
        "dismiss()",
        "data-kxed-secret-reveal=\"once\"",
    ] {
        assert!(!dialog.contains(absent), "{absent}: {dialog}");
    }

    // 没绑关闭动作时按钮在浏览器里收起弹窗，不会关不掉。
    let local = render_reveal(&secret, None);
    assert!(local.contains("x-on:click=\"dismiss()\""), "{local}");
    assert!(!local.contains("data-livecell-click"), "{local}");
}

#[test]
fn modal_form_steps_the_font_down_for_longer_secrets() {
    for (chars, length) in [
        (16, "short"),
        (17, "medium"),
        (48, "medium"),
        (49, "long"),
        (64, "long"),
    ] {
        let secret = OneTimeSecret::new("密".repeat(chars)).modal();
        let html = render_reveal(&secret, None);
        assert!(
            html.contains(&format!("data-kxed-secret-length=\"{length}\"")),
            "{chars}: {html}"
        );
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct ApiKeyRecord {
    id: u64,
    name: String,
}

#[derive(Clone)]
struct ApiKeysResource {
    records: Arc<Mutex<Vec<ApiKeyRecord>>>,
    secrets: SecretRevealStore,
    submitted: Option<Arc<tokio::sync::Barrier>>,
    fail_read: Arc<std::sync::atomic::AtomicBool>,
}

impl ApiKeysResource {
    fn new() -> Self {
        Self {
            records: Arc::new(Mutex::new(vec![ApiKeyRecord {
                id: 1,
                name: "Primary".to_owned(),
            }])),
            secrets: SecretRevealStore::new(),
            submitted: None,
            fail_read: Arc::default(),
        }
    }
}

impl ResourceContract for ApiKeysResource {
    type Record = ApiKeyRecord;
    type Id = u64;

    fn label() -> String {
        "Key".to_owned()
    }

    fn plural_label() -> String {
        "Keys".to_owned()
    }

    fn form() -> Schema {
        Schema::new().component(TextInput::make("name").label("Name").required())
    }

    fn secret_reveal(&self) -> Option<&SecretRevealStore> {
        Some(&self.secrets)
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
        if self
            .fail_read
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            return Err(ResourceError::failed("Read temporarily unavailable"));
        }
        self.records
            .lock()
            .unwrap()
            .iter()
            .find(|item| item.id == *id)
            .cloned()
            .ok_or_else(|| ResourceError::not_found("missing key"))
    }

    async fn create(&self, viewer: &Viewer, data: &Value) -> Result<Self::Id, ResourceError> {
        let id = {
            let mut records = self.records.lock().unwrap();
            let id = records.len() as u64 + 1;
            let name = data["name"].as_str().unwrap_or("unnamed").to_owned();
            records.push(ApiKeyRecord { id, name });
            id
        };
        self.secrets.put(
            viewer,
            OneTimeSecret::new(format!("kx_created_secret_{id}")).label("API Key"),
        );
        if let Some(barrier) = &self.submitted {
            barrier.wait().await;
        }
        Ok(id)
    }

    fn actions(&self) -> Vec<ResourceAction> {
        vec![
            ResourceAction::new("rotate", ActionScope::Record)
                .configure(|action| action.label("Rotate Secret")),
        ]
    }

    async fn authorize_action(
        &self,
        viewer: &Viewer,
        action: &str,
        _id: Option<&Self::Id>,
    ) -> Result<bool, ResourceError> {
        Ok(action == "rotate" && viewer.subject() != Some("readonly"))
    }

    async fn run_action(
        &self,
        viewer: &Viewer,
        action: &str,
        target: &ActionTarget<Self::Id>,
        _data: &Value,
    ) -> Result<(), ResourceError> {
        if action == "rotate"
            && let ActionTarget::Record(id) = target
        {
            self.secrets.put(
                viewer,
                OneTimeSecret::new(format!("kx_rotated_secret_{id}")).label("HMAC Secret"),
            );
            if let Some(barrier) = &self.submitted {
                barrier.wait().await;
            }
        }
        Ok(())
    }
}

fn runtime_for(keys: &ApiKeysResource, after_create: AfterCreate) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    let list = keys.clone();
    runtime
        .page("/keys", move || ListPage::make(list.clone()))
        .expect("list route");
    let create = keys.clone();
    runtime
        .page("/keys/create", move || {
            CreatePage::make(create.clone()).after_create(after_create)
        })
        .expect("create route");
    let view = keys.clone();
    runtime
        .page("/keys/{id}", move || ViewPage::make(view.clone()))
        .expect("view route");
    let edit = keys.clone();
    runtime
        .page("/keys/{id}/edit", move || EditPage::make(edit.clone()))
        .expect("edit route");
    runtime
}
