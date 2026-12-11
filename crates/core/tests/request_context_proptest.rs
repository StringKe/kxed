use kxed_core::auth::{
    AttrValue, AuthContext, Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture,
    FilterPlan, FilterRequest, PrincipalUid, RecentAuth,
};
use kxed_core::plugin::AppState;
use kxed_core::{GuardName, Identity, IdentitySet, RequestContext};
use proptest::prelude::*;
use std::collections::{BTreeMap, BTreeSet};
use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, PartialEq, Eq)]
struct TagAttachment(String);

#[derive(Debug, Clone, PartialEq, Eq)]
struct NumAttachment(u64);

struct TaggedAuthorizer(u64);

impl Authorizer for TaggedAuthorizer {
    fn inspect<'a>(
        &'a self,
        _request: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        let tag = self.0;
        Box::pin(async move { Ok(AuthzDecision::allow(vec![format!("authz-{tag}")], tag)) })
    }

    fn plan_filter<'a>(
        &'a self,
        _request: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

fn guard_strategy() -> impl Strategy<Value = String> {
    "[a-z][a-z0-9_]{0,11}"
}

fn subject_strategy() -> impl Strategy<Value = String> {
    "[a-zA-Z0-9._-]{1,18}"
}

fn principal_type_strategy() -> impl Strategy<Value = String> {
    prop_oneof![
        Just("User".to_owned()),
        Just("Employee".to_owned()),
        Just("Service".to_owned()),
        Just("Hub::Employee".to_owned()),
        Just("Ops::AdminUser".to_owned()),
    ]
}

fn opt_token_strategy() -> impl Strategy<Value = Option<String>> {
    prop::option::of("[a-zA-Z0-9._:-]{1,16}")
}

fn attr_value_strategy() -> impl Strategy<Value = AttrValue> {
    prop_oneof![
        any::<bool>().prop_map(AttrValue::Bool),
        any::<i64>().prop_map(AttrValue::Int),
        "[a-zA-Z0-9 _.-]{0,16}".prop_map(AttrValue::String),
    ]
}

fn metadata_strategy() -> impl Strategy<Value = BTreeMap<String, AttrValue>> {
    prop::collection::btree_map("[a-z][a-z0-9_]{0,10}", attr_value_strategy(), 0..5)
}

fn abilities_strategy() -> impl Strategy<Value = BTreeSet<String>> {
    prop::collection::btree_set("[a-z][a-z0-9:._-]{1,14}", 0..4)
}

fn recent_auth_strategy() -> impl Strategy<Value = Option<RecentAuth>> {
    prop::option::of((any::<bool>(), 0u64..3600, "[a-z0-9_]{1,10}").prop_map(
        |(verified, age_secs, factor)| {
            if verified {
                RecentAuth::verified(age_secs, factor)
            } else {
                RecentAuth::unverified()
            }
        },
    ))
}

fn principal_uid_strategy() -> impl Strategy<Value = PrincipalUid> {
    (principal_type_strategy(), subject_strategy())
        .prop_map(|(ty, id)| PrincipalUid::new(ty, id).expect("valid principal uid"))
}

fn auth_context_strategy() -> impl Strategy<Value = AuthContext> {
    (
        (
            opt_token_strategy(),
            any::<bool>(),
            abilities_strategy(),
            recent_auth_strategy(),
            prop::option::of(principal_uid_strategy()),
            prop::option::of(principal_uid_strategy()),
        ),
        (
            opt_token_strategy(),
            any::<bool>(),
            prop::option::of(any::<[u8; 4]>().prop_map(|b| IpAddr::V4(Ipv4Addr::from(b)))),
            opt_token_strategy(),
            opt_token_strategy(),
            opt_token_strategy(),
            metadata_strategy(),
        ),
    )
        .prop_map(
            |(
                (tenant, is_restricted, abilities, recent_auth, impersonator, on_behalf_of),
                (scheme, is_cookie, client_ip, cred_id, req_id, sys_reason, metadata),
            )| AuthContext {
                tenant,
                is_restricted_token: is_restricted,
                token_abilities: abilities,
                recent_auth,
                impersonator,
                on_behalf_of,
                auth_scheme: scheme,
                is_cookie_session: is_cookie,
                client_ip,
                credential_id: cred_id,
                request_id: req_id,
                system_call_reason: sys_reason,
                metadata,
            },
        )
}

#[derive(Debug, Clone)]
struct ParentSpec {
    request_id: String,
    guard: String,
    subject: String,
    scheme: String,
    principal: Option<PrincipalUid>,
    auth_ctx: Option<AuthContext>,
    authorizer_tag: Option<u64>,
    deadline_ms: Option<u64>,
    cancellable: bool,
    tag_attachment: Option<String>,
    num_attachment: Option<u64>,
}

fn parent_spec_strategy() -> impl Strategy<Value = ParentSpec> {
    (
        "[a-z0-9-]{4,16}",
        guard_strategy(),
        subject_strategy(),
        prop_oneof![
            Just("session".to_owned()),
            Just("sso".to_owned()),
            Just("pat".to_owned())
        ],
        prop::option::of(principal_uid_strategy()),
        prop::option::of(auth_context_strategy()),
        prop::option::of(any::<u64>()),
        prop::option::of(1u64..60_000),
        any::<bool>(),
        prop::option::of("[a-zA-Z0-9_-]{1,16}"),
        prop::option::of(any::<u64>()),
    )
        .prop_map(|t| ParentSpec {
            request_id: t.0,
            guard: t.1,
            subject: t.2,
            scheme: t.3,
            principal: t.4,
            auth_ctx: t.5,
            authorizer_tag: t.6,
            deadline_ms: t.7,
            cancellable: t.8,
            tag_attachment: t.9,
            num_attachment: t.10,
        })
}

fn build_parent(
    spec: &ParentSpec,
) -> (RequestContext, Option<Instant>, Option<Arc<dyn Authorizer>>) {
    let deadline = spec
        .deadline_ms
        .map(|ms| Instant::now() + Duration::from_millis(ms));
    let cancel = spec.cancellable.then(CancellationToken::new);
    let ctx = RequestContext::with_options(
        spec.request_id.clone(),
        AppState::default(),
        deadline,
        cancel,
    );
    let guard = GuardName::new(spec.guard.clone()).expect("valid guard");
    let identity = Arc::new(
        Identity::new(guard, spec.subject.clone(), spec.scheme.clone()).expect("valid identity"),
    );
    ctx.set_identities(IdentitySet::single(identity))
        .expect("set identities");
    if let Some(principal) = &spec.principal {
        ctx.set_principal(principal.clone()).expect("set principal");
    }
    if let Some(auth_ctx) = &spec.auth_ctx {
        ctx.set_auth_context(auth_ctx.clone())
            .expect("set auth context");
    }
    let authorizer: Option<Arc<dyn Authorizer>> = spec
        .authorizer_tag
        .map(|tag| Arc::new(TaggedAuthorizer(tag)) as Arc<dyn Authorizer>);
    if let Some(authz) = &authorizer {
        ctx.set_authorizer(Arc::clone(authz))
            .expect("set authorizer");
    }
    if let Some(tag) = &spec.tag_attachment {
        ctx.attach(Arc::new(TagAttachment(tag.clone())));
    }
    if let Some(num) = spec.num_attachment {
        ctx.attach(Arc::new(NumAttachment(num)));
    }
    (ctx, deadline, authorizer)
}

fn assert_authorizer_preserved(
    expected: &Option<Arc<dyn Authorizer>>,
    actual: Option<Arc<dyn Authorizer>>,
) {
    match (expected, actual) {
        (Some(a), Some(b)) => assert!(Arc::ptr_eq(a, &b)),
        (None, None) => {}
        _ => panic!("authorizer presence mismatch"),
    }
}

fn assert_attachments_preserved(spec: &ParentSpec, child: &RequestContext) {
    assert_eq!(
        child.attachment::<TagAttachment>().map(|v| v.0.clone()),
        spec.tag_attachment
    );
    assert_eq!(
        child.attachment::<NumAttachment>().map(|v| v.0),
        spec.num_attachment
    );
}

fn with_default_request_id(mut ctx: AuthContext, request_id: &str) -> AuthContext {
    if ctx.request_id.is_none() {
        ctx.request_id = Some(request_id.to_owned());
    }
    ctx
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn fork_detached_and_cancellable_preserve_all_security_fields_and_attachments(
        spec in parent_spec_strategy(),
        child_deadline_ms in prop::option::of(1u64..30_000),
    ) {
        let (parent, _deadline, authorizer) = build_parent(&spec);
        let expected_principal = parent.principal();
        let expected_auth_ctx = parent.auth_context();
        let child_deadline = child_deadline_ms.map(|ms| Instant::now() + Duration::from_millis(ms));

        let detached = parent.fork_detached(AppState::default(), child_deadline);
        prop_assert_eq!(detached.request_id(), spec.request_id.as_str());
        prop_assert_eq!(detached.deadline(), child_deadline);
        prop_assert!(detached.cancellation().is_none());
        let detached_id = detached.identity().expect("detached identity");
        prop_assert_eq!(detached_id.guard().as_str(), spec.guard.as_str());
        prop_assert_eq!(detached_id.subject(), spec.subject.as_str());
        prop_assert_eq!(detached.principal(), expected_principal.clone());
        prop_assert_eq!(detached.auth_context(), expected_auth_ctx.clone());
        assert_authorizer_preserved(&authorizer, detached.authorizer());
        assert_attachments_preserved(&spec, &detached);

        // Mutating child attachments must not leak back into parent.
        detached.attach(Arc::new(TagAttachment("mutated-in-child".to_owned())));
        prop_assert_eq!(
            parent.attachment::<TagAttachment>().map(|v| v.0.clone()),
            spec.tag_attachment.clone()
        );

        let token = CancellationToken::new();
        let cancellable = parent.fork_cancellable(AppState::default(), token.clone());
        prop_assert_eq!(cancellable.request_id(), spec.request_id.as_str());
        prop_assert_eq!(cancellable.deadline(), None);
        let child_token = cancellable.cancellation().expect("cancellable token");
        prop_assert!(!child_token.is_cancelled());
        token.cancel();
        prop_assert!(child_token.is_cancelled());
        let cancel_id = cancellable.identity().expect("cancellable identity");
        prop_assert_eq!(cancel_id.guard().as_str(), spec.guard.as_str());
        prop_assert_eq!(cancel_id.subject(), spec.subject.as_str());
        prop_assert_eq!(cancellable.principal(), expected_principal);
        prop_assert_eq!(cancellable.auth_context(), expected_auth_ctx);
        assert_authorizer_preserved(&authorizer, cancellable.authorizer());
        assert_attachments_preserved(&spec, &cancellable);
    }

    #[test]
    fn fork_scoped_identity_preserves_same_subject_and_never_leaks_across_subjects_or_anonymous(
        spec in parent_spec_strategy(),
        other_guard in guard_strategy(),
        other_subject in subject_strategy(),
        alt_scheme in prop_oneof![Just("session".to_owned()), Just("jwt".to_owned())],
    ) {
        let (parent, deadline, authorizer) = build_parent(&spec);

        let same_target = Arc::new(
            Identity::new(
                GuardName::new(spec.guard.clone()).unwrap(),
                spec.subject.clone(),
                alt_scheme.clone(),
            )
            .unwrap(),
        );
        let same_child = parent.fork_scoped_identity(AppState::default(), Some(Arc::clone(&same_target)));
        prop_assert_eq!(same_child.request_id(), spec.request_id.as_str());
        prop_assert_eq!(same_child.deadline(), deadline);
        prop_assert_eq!(same_child.cancellation().is_some(), spec.cancellable);
        if alt_scheme == spec.scheme {
            prop_assert_eq!(same_child.principal(), parent.principal());
            let expected_same_ctx = spec
                .auth_ctx
                .clone()
                .unwrap_or_else(|| AuthContext::from_identity(&same_target));
            prop_assert_eq!(
                same_child.auth_context(),
                with_default_request_id(expected_same_ctx, &spec.request_id)
            );
        } else {
            prop_assert_eq!(
                same_child.principal(),
                Some(PrincipalUid::new(spec.guard.as_str(), spec.subject.as_str()).unwrap())
            );
            prop_assert_eq!(
                same_child.auth_context(),
                with_default_request_id(AuthContext::from_identity(&same_target), &spec.request_id)
            );
        }
        assert_authorizer_preserved(&authorizer, same_child.authorizer());
        assert_attachments_preserved(&spec, &same_child);

        let anon_child = parent.fork_scoped_identity(AppState::default(), None);
        prop_assert!(anon_child.identities().is_none());
        prop_assert!(anon_child.principal().is_none());
        prop_assert_eq!(
            anon_child.auth_context(),
            with_default_request_id(AuthContext::default(), &spec.request_id)
        );
        prop_assert_eq!(anon_child.deadline(), deadline);
        assert_authorizer_preserved(&authorizer, anon_child.authorizer());
        assert_attachments_preserved(&spec, &anon_child);
        prop_assert!(anon_child.set_auth_context(AuthContext::new()).is_ok());

        let diff_target = Arc::new(
            Identity::new(
                GuardName::new(other_guard.clone()).unwrap(),
                other_subject.clone(),
                alt_scheme,
            )
            .unwrap(),
        );
        let diff_child = parent.fork_scoped_identity(AppState::default(), Some(Arc::clone(&diff_target)));
        let is_same = other_guard == spec.guard && other_subject == spec.subject;
        if is_same {
            prop_assert_eq!(diff_child.principal(), parent.principal());
        } else {
            prop_assert_eq!(
                diff_child.principal(),
                PrincipalUid::new(other_guard.as_str(), other_subject.as_str()).ok()
            );
            prop_assert_eq!(
                diff_child.auth_context(),
                with_default_request_id(AuthContext::from_identity(&diff_target), &spec.request_id)
            );
            prop_assert!(diff_child
                .set_principal(PrincipalUid::new("Fresh", "sub").unwrap())
                .is_ok());
            prop_assert!(diff_child.set_auth_context(AuthContext::new()).is_ok());
        }
        let child_id = diff_child.identity().expect("scoped target identity");
        prop_assert_eq!(child_id.guard().as_str(), other_guard.as_str());
        prop_assert_eq!(child_id.subject(), other_subject.as_str());
        assert_authorizer_preserved(&authorizer, diff_child.authorizer());
        assert_attachments_preserved(&spec, &diff_child);
    }

    #[test]
    fn fork_with_override_replaces_identity_triple_and_keeps_request_authorizer_and_attachments(
        spec in parent_spec_strategy(),
        new_guard in guard_strategy(),
        new_subject in subject_strategy(),
        new_principal in principal_uid_strategy(),
        new_auth_ctx in auth_context_strategy(),
        override_deadline_ms in prop::option::of(1u64..30_000),
    ) {
        let (parent, _deadline, authorizer) = build_parent(&spec);
        let override_deadline =
            override_deadline_ms.map(|ms| Instant::now() + Duration::from_millis(ms));
        let new_identity = Arc::new(
            Identity::new(
                GuardName::new(new_guard.clone()).unwrap(),
                new_subject.clone(),
                "mcp_pat",
            )
            .unwrap(),
        );

        let child = parent.fork_with_override(
            AppState::default(),
            override_deadline,
            new_identity,
            new_principal.clone(),
            new_auth_ctx.clone(),
        );
        prop_assert_eq!(child.request_id(), spec.request_id.as_str());
        prop_assert_eq!(child.deadline(), override_deadline);
        prop_assert_eq!(child.cancellation().is_some(), spec.cancellable);
        let child_id = child.identity().expect("overridden identity");
        prop_assert_eq!(child_id.guard().as_str(), new_guard.as_str());
        prop_assert_eq!(child_id.subject(), new_subject.as_str());
        prop_assert_eq!(child_id.scheme(), "mcp_pat");
        prop_assert_eq!(child.principal(), Some(new_principal));
        prop_assert_eq!(
            child.auth_context(),
            with_default_request_id(new_auth_ctx, &spec.request_id)
        );
        assert_authorizer_preserved(&authorizer, child.authorizer());
        assert_attachments_preserved(&spec, &child);
    }

    #[test]
    fn auth_context_fill_missing_from_never_clobbers_explicit_fields(
        primary in auth_context_strategy(),
        fallback in auth_context_strategy(),
    ) {
        let mut merged = primary.clone();
        merged.fill_missing_from(fallback.clone());

        prop_assert_eq!(merged.tenant, primary.tenant.or(fallback.tenant));
        if primary.is_restricted_token {
            prop_assert!(merged.is_restricted_token);
            prop_assert_eq!(merged.token_abilities, primary.token_abilities);
        } else if fallback.is_restricted_token {
            prop_assert!(merged.is_restricted_token);
            prop_assert_eq!(merged.token_abilities, fallback.token_abilities);
        } else {
            prop_assert!(!merged.is_restricted_token);
            prop_assert_eq!(merged.token_abilities, primary.token_abilities);
        }
        prop_assert_eq!(merged.recent_auth, primary.recent_auth.or(fallback.recent_auth));
        prop_assert_eq!(merged.impersonator, primary.impersonator.or(fallback.impersonator));
        prop_assert_eq!(merged.on_behalf_of, primary.on_behalf_of.or(fallback.on_behalf_of));
        prop_assert_eq!(merged.auth_scheme, primary.auth_scheme.or(fallback.auth_scheme));
        prop_assert_eq!(
            merged.is_cookie_session,
            primary.is_cookie_session || fallback.is_cookie_session
        );
        prop_assert_eq!(merged.client_ip, primary.client_ip.or(fallback.client_ip));
        prop_assert_eq!(merged.credential_id, primary.credential_id.or(fallback.credential_id));
        prop_assert_eq!(merged.request_id, primary.request_id.or(fallback.request_id));
        prop_assert_eq!(
            merged.system_call_reason,
            primary.system_call_reason.or(fallback.system_call_reason)
        );
        for (k, v) in &primary.metadata {
            prop_assert_eq!(merged.metadata.get(k), Some(v));
        }
        for (k, v) in &fallback.metadata {
            if !primary.metadata.contains_key(k) {
                prop_assert_eq!(merged.metadata.get(k), Some(v));
            }
        }
        prop_assert_eq!(
            merged.metadata.len(),
            primary
                .metadata
                .keys()
                .chain(fallback.metadata.keys())
                .collect::<BTreeSet<_>>()
                .len()
        );
    }
}
