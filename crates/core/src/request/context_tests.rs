use super::*;
use crate::GuardName;

#[test]
fn identity_is_shared_and_can_only_be_set_once() {
    let deadline = Instant::now();
    let context =
        RequestContext::cancellable_with_deadline("request", AppState::default(), deadline);
    let cancellation = context.cancellation().unwrap();
    let clone = context.clone();
    let guard = GuardName::new("user").unwrap();
    let identity = Arc::new(Identity::new(guard.clone(), "subject", "session").unwrap());
    assert!(!context.has_identity());
    context
        .set_identities(IdentitySet::new(Some(guard)))
        .unwrap();
    assert!(!context.has_identity());
    context.set_identity(identity.clone()).unwrap();
    assert!(clone.has_identity());
    assert!(Arc::ptr_eq(&clone.identity().unwrap(), &identity));
    assert!(Arc::ptr_eq(&clone.identity_of("user").unwrap(), &identity));
    assert!(clone.identity_of("admin").is_none());
    assert_eq!(
        clone.set_identity(identity),
        Err(IdentitySetError::AlreadySet)
    );
    assert_eq!(context.request_id(), "request");
    assert_eq!(context.deadline(), Some(deadline));
    context.cancel();
    assert!(cancellation.is_cancelled());
    context.cancel();

    let deadline_only = RequestContext::with_deadline("deadline", AppState::default(), deadline);
    assert_eq!(deadline_only.deadline(), Some(deadline));
    assert!(deadline_only.cancellation().is_none());
}

#[test]
fn a_cancellable_context_hands_out_one_token_that_follows_cancel_in_either_order() {
    let early = RequestContext::cancellable("early", AppState::default());
    early.cancel();
    assert!(early.cancellation().unwrap().is_cancelled());

    let late = RequestContext::cancellable("late", AppState::default());
    let token = late.cancellation().unwrap();
    assert!(!token.is_cancelled());
    late.cancel();
    assert!(token.is_cancelled());
    assert!(late.cancellation().unwrap().is_cancelled());

    assert!(
        RequestContext::new("plain", AppState::default())
            .cancellation()
            .is_none()
    );
}

#[test]
fn the_deadline_set_cookie_is_taken_once_and_the_latest_registration_wins() {
    let context = RequestContext::new("request", AppState::default());
    assert!(context.take_deadline_set_cookie().is_none());
    context.register_deadline_set_cookie(|| Some(HeaderValue::from_static("first=1")));
    context.register_deadline_set_cookie(|| Some(HeaderValue::from_static("second=2")));
    assert_eq!(
        context.take_deadline_set_cookie(),
        Some(HeaderValue::from_static("second=2"))
    );
    assert!(context.take_deadline_set_cookie().is_none());
}

#[test]
fn unavailable_marks_are_kept_without_counting_as_an_identity() {
    let context = RequestContext::new("request", AppState::default());
    let admin = GuardName::new("admin").unwrap();
    let mut marked = IdentitySet::new(Some(admin.clone()));
    marked.mark_unavailable(admin);
    context.set_identities(marked).unwrap();
    assert!(!context.has_identity());
    assert!(context.identity().is_none());
    assert!(context.is_identity_unavailable());
    assert!(context.is_identity_unavailable_of("admin"));
    assert!(!context.is_identity_unavailable_of("user"));
}

struct StubAuthorizer;

impl Authorizer for StubAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a crate::auth::AuthzRequest,
    ) -> crate::auth::BoxFuture<'a, Result<crate::auth::AuthzDecision, AuthzError>> {
        Box::pin(async { Ok(crate::auth::AuthzDecision::allow(vec!["stub".into()], 0)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a crate::auth::FilterRequest,
    ) -> crate::auth::BoxFuture<'a, Result<crate::auth::FilterPlan, AuthzError>> {
        Box::pin(async { Ok(crate::auth::FilterPlan::AllowAll) })
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Tag(&'static str);

fn rich_request() -> (
    RequestContext,
    Arc<Identity>,
    PrincipalUid,
    Arc<dyn Authorizer>,
) {
    let request = RequestContext::cancellable("req-fork-1", AppState::default());
    let identity =
        Arc::new(Identity::new(GuardName::new("user").unwrap(), "aping", "session").unwrap());
    let principal = PrincipalUid::new("Employee", "aping").unwrap();
    let auth = AuthContext::new()
        .with_tenant("acme")
        .with_metadata("department", crate::auth::AttrValue::from("ops"));
    let authorizer: Arc<dyn Authorizer> = Arc::new(StubAuthorizer);
    request.set_identity(Arc::clone(&identity)).unwrap();
    request.set_principal(principal.clone()).unwrap();
    request.set_auth_context(auth).unwrap();
    request.set_authorizer(Arc::clone(&authorizer)).unwrap();
    request.attach(Arc::new(Tag("site-a")));
    (request, identity, principal, authorizer)
}

#[test]
fn fork_detached_preserves_security_context_and_detaches_cancellation() {
    let (source, identity, principal, authorizer) = rich_request();
    let deadline = Instant::now();
    let forked = source.fork_detached(AppState::default(), Some(deadline));
    source.cancel();

    assert_eq!(forked.request_id(), "req-fork-1");
    assert_eq!(forked.deadline(), Some(deadline));
    assert!(forked.cancellation().is_none());
    assert_eq!(forked.identity().as_deref(), Some(identity.as_ref()));
    assert_eq!(forked.principal(), Some(principal));
    assert_eq!(forked.auth_context().tenant.as_deref(), Some("acme"));
    assert_eq!(
        forked.auth_context().metadata.get("department"),
        Some(&crate::auth::AttrValue::from("ops"))
    );
    assert!(Arc::ptr_eq(&forked.authorizer().unwrap(), &authorizer));
    assert_eq!(forked.attachment::<Tag>().as_deref(), Some(&Tag("site-a")));
}

#[test]
fn fork_cancellable_preserves_security_context_with_independent_cancel() {
    let (source, identity, principal, authorizer) = rich_request();
    let token = CancellationToken::new();
    let forked = source.fork_cancellable(AppState::default(), token.clone());
    source.cancel();

    assert_eq!(forked.request_id(), "req-fork-1");
    assert!(forked.deadline().is_none());
    assert!(!forked.cancellation().unwrap().is_cancelled());
    forked.cancel();
    assert!(token.is_cancelled());
    assert_eq!(forked.identity().as_deref(), Some(identity.as_ref()));
    assert_eq!(forked.principal(), Some(principal));
    assert_eq!(forked.auth_context().tenant.as_deref(), Some("acme"));
    assert_eq!(
        forked.auth_context().metadata.get("department"),
        Some(&crate::auth::AttrValue::from("ops"))
    );
    assert!(Arc::ptr_eq(&forked.authorizer().unwrap(), &authorizer));
    assert_eq!(forked.attachment::<Tag>().as_deref(), Some(&Tag("site-a")));
}

#[test]
fn fork_scoped_identity_preserves_security_for_same_subject_and_resets_for_other() {
    let (source, identity, principal, authorizer) = rich_request();
    let same = source.fork_scoped_identity(AppState::default(), Some(Arc::clone(&identity)));
    assert_eq!(same.principal(), Some(principal));
    assert_eq!(same.auth_context().tenant.as_deref(), Some("acme"));
    assert!(Arc::ptr_eq(&same.authorizer().unwrap(), &authorizer));
    assert_eq!(same.attachment::<Tag>().as_deref(), Some(&Tag("site-a")));

    let other_id =
        Arc::new(Identity::new(GuardName::new("user").unwrap(), "bob", "session").unwrap());
    let switched = source.fork_scoped_identity(AppState::default(), Some(other_id));
    assert_eq!(
        switched.principal(),
        Some(PrincipalUid::new("user", "bob").unwrap())
    );
    assert!(switched.auth_context().tenant.is_none());
    assert!(Arc::ptr_eq(&switched.authorizer().unwrap(), &authorizer));

    let anon = source.fork_scoped_identity(AppState::default(), None);
    assert!(anon.identity().is_none());
    assert!(anon.principal().is_none());
    assert!(Arc::ptr_eq(&anon.authorizer().unwrap(), &authorizer));
}

#[test]
fn fork_with_override_replaces_identity_triad_but_keeps_request_authorizer_and_attachments() {
    let (source, _, _, authorizer) = rich_request();
    let pat_id =
        Arc::new(Identity::new(GuardName::new("mcp_pat").unwrap(), "bot-1", "pat").unwrap());
    let pat_principal = PrincipalUid::new("ServiceAccount", "bot-1").unwrap();
    let pat_auth = AuthContext::new().with_tenant("partner");
    let deadline = Instant::now();

    let forked = source.fork_with_override(
        AppState::default(),
        Some(deadline),
        pat_id,
        pat_principal.clone(),
        pat_auth,
    );
    assert_eq!(forked.request_id(), "req-fork-1");
    assert_eq!(forked.deadline(), Some(deadline));
    assert_eq!(forked.principal(), Some(pat_principal));
    assert_eq!(forked.auth_context().tenant.as_deref(), Some("partner"));
    assert!(Arc::ptr_eq(&forked.authorizer().unwrap(), &authorizer));
    assert_eq!(forked.attachment::<Tag>().as_deref(), Some(&Tag("site-a")));
}

#[test]
fn fork_scoped_identity_rejects_auth_inheritance_for_restricted_pat_or_mismatched_scope() {
    let parent_id = Arc::new(
        Identity::new(GuardName::new("user").unwrap(), "alice", "session")
            .unwrap()
            .with_tenant("acme")
            .unwrap()
            .with_auth_session("sess-1")
            .unwrap(),
    );
    let source = RequestContext::new("req-ce-ctx-1", AppState::default());
    source.set_identity(Arc::clone(&parent_id)).unwrap();
    source
        .set_principal(PrincipalUid::new("Employee", "alice").unwrap())
        .unwrap();
    let mut parent_auth = AuthContext::new()
        .with_tenant("acme")
        .with_metadata("department", crate::auth::AttrValue::from("ops"));
    parent_auth.recent_auth = Some(crate::auth::RecentAuth::verified(10, "passkey"));
    source.set_auth_context(parent_auth).unwrap();

    let pat_id = Arc::new(
        Identity::new(GuardName::new("user").unwrap(), "alice", "pat")
            .unwrap()
            .with_tenant("acme")
            .unwrap()
            .with_credential_id("pat-1")
            .unwrap()
            .with_abilities(["orders:read"])
            .unwrap(),
    );
    let pat_fork = source.fork_scoped_identity(AppState::default(), Some(pat_id));
    assert_eq!(
        pat_fork.principal(),
        Some(PrincipalUid::new("user", "alice").unwrap())
    );
    assert!(pat_fork.auth_context().is_restricted_token);
    assert!(pat_fork.auth_context().recent_auth.is_none());
    assert!(!pat_fork.auth_context().metadata.contains_key("department"));

    let cross_tenant = Arc::new(
        Identity::new(GuardName::new("user").unwrap(), "alice", "session")
            .unwrap()
            .with_tenant("beta")
            .unwrap()
            .with_auth_session("sess-1")
            .unwrap(),
    );
    let tenant_fork = source.fork_scoped_identity(AppState::default(), Some(cross_tenant));
    assert_eq!(
        tenant_fork.principal(),
        Some(PrincipalUid::new("user", "alice").unwrap())
    );
    assert_eq!(tenant_fork.auth_context().tenant.as_deref(), Some("beta"));
    assert!(tenant_fork.auth_context().recent_auth.is_none());

    let other_session = Arc::new(
        Identity::new(GuardName::new("user").unwrap(), "alice", "session")
            .unwrap()
            .with_tenant("acme")
            .unwrap()
            .with_auth_session("sess-2")
            .unwrap(),
    );
    let session_fork = source.fork_scoped_identity(AppState::default(), Some(other_session));
    assert!(session_fork.auth_context().recent_auth.is_none());

    let operator = Identity::new(GuardName::new("admin").unwrap(), "root", "session").unwrap();
    let impersonated = Arc::new(
        Identity::new(GuardName::new("user").unwrap(), "alice", "session")
            .unwrap()
            .with_tenant("acme")
            .unwrap()
            .with_auth_session("sess-1")
            .unwrap()
            .with_impersonator(operator)
            .unwrap(),
    );
    let imp_fork = source.fork_scoped_identity(AppState::default(), Some(impersonated));
    assert!(imp_fork.auth_context().recent_auth.is_none());
}
