mod access;
mod consistency;
mod contract;
mod events;
mod governance;
mod input;
mod layers;
mod pipeline;
mod positions;
mod reliable_reset;
mod session;
mod stream_alias;
mod stream_macro;
mod streams;
mod uploads;

use crate::procedure::{BoundResourceAdapters, ProcedureBind};
use kxed_core::auth::{
    AccessResource, AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    ColumnMapping, DenyReason, FilterPlan, FilterRequest,
};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Note {
    pub(super) id: u64,
    pub(super) owner: &'static str,
}

impl AccessResource for Note {
    const ENTITY_TYPE: &'static str = "Note";

    fn resource_id(&self) -> String {
        self.id.to_string()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        BTreeMap::from([("owner".to_owned(), AttrValue::String(self.owner.to_owned()))])
    }

    fn column_mappings() -> Vec<ColumnMapping> {
        Vec::new()
    }
}

const NOTES: [Note; 2] = [
    Note {
        id: 1,
        owner: "ann",
    },
    Note {
        id: 2,
        owner: "bob",
    },
];

/// 与 seaorm 的 `Found<E>` 同名同形的测试绑定：宏按类型末段认出它。
#[derive(Debug)]
pub(super) struct Found<T>(pub(super) Note, std::marker::PhantomData<T>);

pub(super) struct NoteTable;

impl ProcedureBind for Found<NoteTable> {
    type Key = u64;
    type Resource = Note;

    async fn bind(_ctx: &AppCtx, key: u64) -> Result<Self, AppErr> {
        NOTES
            .iter()
            .find(|note| note.id == key)
            .cloned()
            .map(|note| Self(note, std::marker::PhantomData))
            .ok_or_else(AppErr::not_found)
    }

    fn resource(&self) -> &Note {
        &self.0
    }
}

/// 统一 `kxed_core::auth::Authorizer` 测试实现：
/// - `ann`：允许 `note.write`、`view`、`update`
/// - `sam`：允许 `role:staff`、`note.read`、`view`
/// - `kim`：允许 `role:staff`、`role:editor`、`note.write`、`note.read`、`view`
/// - `bob`：默认无权限（模拟非 owner）
/// - `purge`：全员拒绝
struct TestAuthorizer;

impl Authorizer for TestAuthorizer {
    fn inspect<'a>(
        &'a self,
        req: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let subject = req.principal.id();
            let owner = req.resource_attrs.get("owner").and_then(|v| match v {
                AttrValue::String(s) => Some(s.as_str()),
                _ => None,
            });
            let is_owner = owner.is_some_and(|o| o == subject);
            let is_staff = matches!(subject, "sam" | "kim");
            let allowed = match req.action.as_str() {
                "view" => is_owner || is_staff,
                "update" => is_owner,
                "purge" => false,
                "role:staff" => is_staff,
                "role:editor" => subject == "kim",
                "note.write" => matches!(subject, "ann" | "kim"),
                "note.read" => matches!(subject, "sam" | "kim"),
                _ => false,
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["test-allow".to_owned()], 1))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    1,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::DenyAll) })
    }
}

pub(super) fn guard() -> GuardName {
    GuardName::new("user").unwrap()
}

pub(super) fn state() -> AppState {
    let state = AppState::default();
    let authorizer: Arc<dyn Authorizer> = Arc::new(TestAuthorizer);
    state.insert("test", authorizer).unwrap();
    let mut adapters = BoundResourceAdapters::new();
    adapters.register::<Note>();
    state.insert("test", adapters).unwrap();
    state
}

pub(super) fn as_user(state: &AppState, subject: &str) -> AppCtx {
    let request = RequestContext::new("request", state.clone());
    let identity = Identity::new(guard(), subject, "session").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

pub(super) fn anonymous(state: &AppState) -> AppCtx {
    AppCtx::with_request(RequestContext::new("request", state.clone()))
}
