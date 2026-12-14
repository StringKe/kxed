use super::HostProcedures;
use crate::livecell::app_ctx::LivecellAppCtx;
use kxed_core::auth::{
    AccessResource, AttrValue, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    DenyReason, FilterPlan, FilterRequest,
};
use kxed_core::plugin::AppState;
use kxed_core::testing::PluginHarness;
use kxed_core::{AppCtx, AppErr, GuardName, Identity, RequestContext, StatusCode};
use kxed_livecell::{LiveErrorKind, ProcedureRunner, Viewer};
use kxed_runtime::procedure::{
    mutation, query, subscription, BoundResourceAdapters, Credential, IdentityResolution,
    ProcedureBind, Streamed,
};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// 用例并发运行，函数体按 title 记录，各用例只看自己的 title。
static EDITED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn edited(title: &str) -> bool {
    EDITED.lock().unwrap().iter().any(|seen| seen == title)
}
static PAGE_READS: AtomicUsize = AtomicUsize::new(0);

#[derive(Debug, serde::Serialize, serde::Deserialize, garde::Validate, utoipa::ToSchema)]
struct Edit {
    #[garde(length(chars, min = 1, max = 64))]
    title: String,
    #[garde(range(max = 5))]
    priority: u8,
}

#[derive(Debug, Clone)]
struct Ticket {
    owner: String,
}

#[derive(Debug)]
struct Found<T>(Ticket, std::marker::PhantomData<T>);

struct Tickets;

impl ProcedureBind for Found<Tickets> {
    type Key = u64;
    type Resource = Ticket;

    async fn bind(_ctx: &AppCtx, key: u64) -> Result<Self, AppErr> {
        Ok(Self(ticket(key), std::marker::PhantomData))
    }

    async fn bind_many(_ctx: &AppCtx, keys: Vec<u64>) -> Result<Vec<Option<Self>>, AppErr> {
        PAGE_READS.fetch_add(1, Ordering::SeqCst);
        Ok(keys
            .into_iter()
            .map(|key| Some(Self(ticket(key), std::marker::PhantomData)))
            .collect())
    }

    fn resource(&self) -> &Ticket {
        &self.0
    }
}

/// 前 3 行属于 ann，其余属于 bob。
fn ticket(key: u64) -> Ticket {
    Ticket {
        owner: if key <= 3 { "ann" } else { "bob" }.to_owned(),
    }
}

#[mutation(name = "lc.tickets.edit", permission = "ticket.write")]
async fn edit_ticket(_ctx: &AppCtx, input: Edit) -> Result<u8, AppErr> {
    EDITED.lock().unwrap().push(input.title.clone());
    Ok(input.priority)
}

#[query(name = "lc.tickets.close", can = "close")]
async fn close_ticket(_ctx: &AppCtx, ticket: Found<Tickets>) -> Result<String, AppErr> {
    Ok(ticket.0.owner)
}

impl AccessResource for Ticket {
    const ENTITY_TYPE: &'static str = "Ticket";

    fn resource_id(&self) -> String {
        self.owner.clone()
    }

    fn resource_attrs(&self) -> BTreeMap<String, AttrValue> {
        let mut attrs = BTreeMap::new();
        attrs.insert("owner".to_owned(), AttrValue::String(self.owner.clone()));
        attrs
    }
}

struct TicketAuthorizer;

impl Authorizer for TicketAuthorizer {
    fn inspect<'a>(
        &'a self,
        request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            let allowed = match request.action.as_str() {
                "ticket.write" => true,
                "close" => {
                    request.resource_attrs.get("owner")
                        == Some(&AttrValue::String(request.principal.id().to_owned()))
                }
                _ => false,
            };
            if allowed {
                Ok(AuthzDecision::allow(vec!["ticket-authz".to_owned()], 0))
            } else {
                Ok(AuthzDecision::deny(
                    Vec::new(),
                    DenyReason::NoMatchingPermit,
                    0,
                ))
            }
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async move { Ok(FilterPlan::AllowAll) })
    }
}

fn guard() -> GuardName {
    GuardName::new("user").unwrap()
}

#[subscription(name = "lc.tickets.watch", permission = "ticket.write")]
async fn watch_tickets(_ctx: &AppCtx) -> Result<Streamed<u8>, AppErr> {
    Ok(Streamed::new(futures_util::stream::iter([Ok(1), Ok(2)])))
}

/// 组件的 `StreamSpec::procedure` 经它打开：页面 viewer 的凭据被撤销时不开流，同一个 call 入口拒绝的结论一致。
#[tokio::test]
async fn a_streaming_procedure_opens_with_the_page_viewer() {
    use futures_util::StreamExt;
    let fixture = fixture().await;
    let stream = fixture
        .runner
        .stream(&viewer("ann"), "lc.tickets.watch", Value::Null)
        .await
        .unwrap();
    let items: Vec<Value> = stream.map(Result::unwrap).collect().await;
    assert_eq!(items, [json!(1), json!(2)]);
    fixture
        .revoked
        .lock()
        .unwrap()
        .insert("ann-session".to_owned());
    let refused = fixture
        .runner
        .stream(&viewer("ann"), "lc.tickets.watch", Value::Null)
        .await;
    assert_eq!(
        refused.err().map(|error| error.kind()),
        Some(LiveErrorKind::Forbidden)
    );
    fixture.finish().await;
}

struct Fixture {
    runner: HostProcedures,
    state: AppState,
    revoked: Arc<Mutex<HashSet<String>>>,
    resolved: Arc<AtomicUsize>,
    /// 置位后认证存储的核对一律失败，模拟存储不可用。
    unavailable: Arc<AtomicBool>,
    running: kxed_core::testing::RunningPluginHarness,
}

async fn fixture() -> Fixture {
    let authorizer: Arc<dyn Authorizer> = Arc::new(TicketAuthorizer);
    let mut adapters = BoundResourceAdapters::new();
    adapters.register::<Ticket>();
    let revoked = Arc::new(Mutex::new(HashSet::new()));
    let resolved = Arc::new(AtomicUsize::new(0));
    let unavailable = Arc::new(AtomicBool::new(false));
    let (gone, count, down) = (revoked.clone(), resolved.clone(), unavailable.clone());
    let resolution = IdentityResolution::new(move |credential: Credential, _| {
        count.fetch_add(1, Ordering::SeqCst);
        let revoked = gone
            .lock()
            .unwrap()
            .contains(credential.auth_session.as_ref());
        let down = down.load(Ordering::SeqCst);
        async move {
            if down {
                return Err(AppErr::authentication_unavailable());
            }
            match revoked {
                true => Err(AppErr::unauthorized()),
                false => Ok(Identity::new(
                    credential.guard,
                    credential.subject.as_ref(),
                    credential.auth_session.as_ref(),
                )
                .unwrap()),
            }
        }
    });
    let running = PluginHarness::new()
        .state(authorizer)
        .state(adapters)
        .state(resolution)
        .boot()
        .await
        .unwrap();
    let state = running.app_state();
    let app = LivecellAppCtx::default();
    app.install(AppCtx::new(state.clone()));
    Fixture {
        runner: HostProcedures::new(app),
        state,
        revoked,
        resolved,
        unavailable,
        running,
    }
}

impl Fixture {
    async fn finish(mut self) {
        self.running.shutdown().await.unwrap();
    }
}

fn viewer(subject: &str) -> Viewer {
    Viewer::authenticated(subject)
        .with_guard("user")
        .with_auth_session(format!("{subject}-session"))
}

#[cfg(feature = "livecell-fly-seaorm")]
mod denied;
mod forms;
mod unverified;

#[tokio::test]
async fn a_page_of_rows_is_admitted_with_one_read_and_one_identity_check() {
    let fixture = fixture().await;
    let reads = PAGE_READS.load(Ordering::SeqCst);
    let keys: Vec<Value> = (1..=25).map(Value::from).collect();
    let ann = viewer("ann");
    let admitted = crate::livecell::viewer_identity::within_turn(async {
        let edit = fixture
            .runner
            .admit_many(&ann, "lc.tickets.edit", Vec::new())
            .await
            .unwrap();
        assert_eq!(edit, [true]);
        fixture
            .runner
            .admit_many(&ann, "lc.tickets.close", keys)
            .await
            .unwrap()
    })
    .await;
    assert_eq!(admitted.iter().filter(|allowed| **allowed).count(), 3);
    assert!(admitted[..3].iter().all(|allowed| *allowed));
    assert_eq!(PAGE_READS.load(Ordering::SeqCst) - reads, 1);
    assert_eq!(fixture.resolved.load(Ordering::SeqCst), 1);
    fixture.finish().await;
}

#[tokio::test]
async fn a_session_revoked_after_render_is_refused_without_running_the_body() {
    let fixture = fixture().await;
    let ann = viewer("ann");
    fixture
        .revoked
        .lock()
        .unwrap()
        .insert("ann-session".to_owned());
    let input = json!({"title": "revoked", "priority": "1"});
    let error = fixture
        .runner
        .call(&ann, "lc.tickets.edit", input)
        .await
        .unwrap_err();
    assert_eq!(error.kind(), LiveErrorKind::Forbidden);
    assert_eq!(
        StatusCode::FORBIDDEN,
        crate::livecell::error_response::live_status(&error)
    );
    let anonymous = fixture
        .runner
        .call(
            &Viewer::anonymous(),
            "lc.tickets.edit",
            json!({"title": "anonymous", "priority": 1}),
        )
        .await
        .unwrap_err();
    assert_eq!(anonymous.kind(), LiveErrorKind::Forbidden);
    assert!(!edited("revoked") && !edited("anonymous"));
    let unknown = fixture
        .runner
        .call(&ann, "lc.tickets.nothing", json!({}))
        .await
        .unwrap_err();
    assert_eq!(unknown.kind(), LiveErrorKind::NotFound);
    fixture.finish().await;
}

#[query(name = "lc.trace.echo_request_id", public)]
async fn echo_request_id(ctx: &AppCtx) -> Result<String, AppErr> {
    Ok(ctx
        .request_context()
        .map(|req| req.request_id().to_owned())
        .unwrap_or_default())
}

#[tokio::test]
async fn livecell_procedure_inherits_current_request_id_and_falls_back_when_absent() {
    let fixture = fixture().await;
    let fallback = fixture
        .runner
        .call(&Viewer::anonymous(), "lc.trace.echo_request_id", json!({}))
        .await
        .unwrap();
    assert_eq!(fallback, json!("livecell-procedure"));

    let req = RequestContext::new("req-lc-inherited-88", AppState::default());
    let inherited = kxed_core::audit::within_request(req, async {
        fixture
            .runner
            .call(&Viewer::anonymous(), "lc.trace.echo_request_id", json!({}))
            .await
            .unwrap()
    })
    .await;
    assert_eq!(inherited, json!("req-lc-inherited-88"));
    fixture.finish().await;
}

struct OverrideAuthorizer;

impl Authorizer for OverrideAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async { Ok(AuthzDecision::allow(vec!["viewer-override".into()], 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

#[query(name = "lc.security.inspect", public)]
async fn inspect_security(ctx: &AppCtx) -> Result<Value, AppErr> {
    let req = ctx.request_context().expect("request context");
    let principal = req.principal().map(|p| p.to_string());
    let auth = req.auth_context();
    let policy = match req.authorizer() {
        Some(authorizer) => {
            let decision = authorizer
                .inspect(&AuthzRequest::new(
                    req.principal().expect("principal"),
                    "security.check",
                ))
                .await
                .map_err(|err| AppErr::internal(err.to_string()))?;
            decision.matched_policies.first().cloned()
        }
        None => None,
    };
    Ok(json!({
        "principal": principal,
        "tenant": auth.tenant,
        "department": auth.metadata.get("department").and_then(|v| match v {
            AttrValue::String(s) => Some(s.as_str()),
            _ => None,
        }),
        "policy": policy,
    }))
}

#[tokio::test]
async fn livecell_procedure_preserves_viewer_principal_auth_context_and_authorizer() {
    let fixture = fixture().await;
    let override_authorizer: Arc<dyn Authorizer> = Arc::new(OverrideAuthorizer);
    let viewer = viewer("aping")
        .with_principal(kxed_core::auth::PrincipalUid::new("Employee", "aping").unwrap())
        .with_auth_context(
            kxed_core::auth::AuthContext::new()
                .with_tenant("acme")
                .with_metadata("department", AttrValue::from("ops")),
        )
        .with_authorizer(override_authorizer);

    let result = fixture
        .runner
        .call(&viewer, "lc.security.inspect", json!({}))
        .await
        .unwrap();
    assert_eq!(
        result,
        json!({
            "principal": "Employee::\"aping\"",
            "tenant": "acme",
            "department": "ops",
            "policy": "viewer-override",
        })
    );
    fixture.finish().await;
}
