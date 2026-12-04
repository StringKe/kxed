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

use crate::procedure::ProcedureBind;
use kxed_core::access::{
    AccessError, Decision, Grants, GuardAccess, GuardAccessRegistry, Policy, PolicyRegistry,
    SharedGuardAccess,
};
use kxed_core::plugin::AppState;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext};
use std::sync::Arc;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Note {
    pub(super) id: u64,
    pub(super) owner: &'static str,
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

/// 作者可以 view 与 update；`staff` 角色可以 view 任何笔记但不能 update；`purge` 对任何人都是 `NotFound`。
struct NotePolicy;

impl Policy<Note> for NotePolicy {
    async fn check(&self, who: &Identity, grants: &Grants, action: &str, note: &Note) -> Decision {
        let owner = who.subject() == note.owner;
        match action {
            "view" if owner || grants.has_role("staff") => Decision::Allow,
            "update" if owner => Decision::Allow,
            "purge" => Decision::NotFound,
            _ => Decision::Deny,
        }
    }
}

struct Roles;

impl GuardAccess for Roles {
    async fn grants(&self, identity: &Identity) -> Result<Grants, AccessError> {
        let (roles, permissions): (&[&str], &[&str]) = match identity.subject() {
            "ann" => (&[], &["note.write"]),
            "sam" => (&["staff"], &["note.read"]),
            "kim" => (&["staff", "editor"], &["note.write", "note.read"]),
            _ => (&[], &[]),
        };
        Ok(Grants::new(roles.iter().copied(), permissions.iter().copied()).unwrap())
    }
}

pub(super) fn guard() -> GuardName {
    GuardName::new("user").unwrap()
}

pub(super) fn state() -> AppState {
    let state = AppState::default();
    let mut policies = PolicyRegistry::new();
    assert!(policies.register(NotePolicy));
    state.insert("test", policies).unwrap();
    let mut access = GuardAccessRegistry::new();
    assert!(access.register(
        guard(),
        SharedGuardAccess::new(Roles),
        kxed_core::testing::UNTESTED_DEADLINE
    ));
    state.insert("test", access).unwrap();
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
