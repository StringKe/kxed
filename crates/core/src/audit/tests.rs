use super::*;
use crate::{ConfigLoader, GuardName, Identity};
use std::sync::Arc;

#[test]
fn actor_ids_convert_only_from_canonical_non_zero_subjects() {
    let admin = |subject: &str| {
        Actor::from_identity(
            &Identity::new(GuardName::new("admin").unwrap(), subject, "test").unwrap(),
        )
    };
    assert_eq!(
        admin("42").id_value(ActorIdKind::BigInt),
        Ok(ActorIdValue::Int(42))
    );
    for subject in [
        "0",
        "-1",
        "042",
        "+42",
        "4 2",
        "alice",
        "9223372036854775808",
    ] {
        assert_eq!(
            admin(subject).id_value(ActorIdKind::BigInt),
            Err(AuditError::ActorIdMismatch(ActorIdKind::BigInt)),
            "{subject}"
        );
    }
    let id = "67e55044-10b1-426f-9247-bb680e5fe0c8";
    assert_eq!(
        admin(id).id_value(ActorIdKind::Uuid),
        Ok(ActorIdValue::Uuid(uuid::Uuid::parse_str(id).unwrap()))
    );
    for subject in [
        "67E55044-10B1-426F-9247-BB680E5FE0C8",
        "67e5504410b1426f9247bb680e5fe0c8",
        "00000000-0000-0000-0000-000000000000",
    ] {
        assert!(admin(subject).id_value(ActorIdKind::Uuid).is_err());
    }
    assert_eq!(
        admin("alice").id_value(ActorIdKind::Varchar(5)),
        Ok(ActorIdValue::Text(Arc::from("alice")))
    );
    assert!(admin("alice!").id_value(ActorIdKind::Varchar(5)).is_err());
}

#[test]
fn internal_and_declared_actors_write_the_zero_id() {
    for (actor, name) in [
        (Actor::system(), "system"),
        (Actor::cron(), "cron"),
        (Actor::scheduler(), "scheduler"),
        (Actor::janitor(), "janitor"),
        (Actor::event(), "event"),
        (Actor::resident(), "resident"),
        (Actor::anonymous("webhook").unwrap(), "webhook"),
    ] {
        assert_eq!(actor.actor_type(), name);
        assert_eq!(
            actor.id_value(ActorIdKind::BigInt),
            Ok(ActorIdValue::Int(0))
        );
        assert_eq!(
            actor.id_value(ActorIdKind::Uuid),
            Ok(ActorIdValue::Uuid(uuid::Uuid::nil()))
        );
        assert_eq!(
            actor.id_value(ActorIdKind::Varchar(8)),
            Ok(ActorIdValue::Text(Arc::from("")))
        );
    }
    assert_eq!(
        Actor::anonymous("Web-Hook"),
        Err(AuditError::InvalidActorType)
    );
    assert_eq!(
        Actor::anonymous("x".repeat(MAX_ACTOR_TYPE_BYTES + 1)),
        Err(AuditError::InvalidActorType)
    );
    assert_eq!(Actor::new("api", ""), Err(AuditError::InvalidActorId));
    assert_eq!(Actor::new("api", "7").unwrap().id(), Some("7"));
    assert_eq!(
        Actor::new("App::AdminUser", "7").unwrap().entity_type(),
        "App::AdminUser"
    );
}

#[test]
fn stamp_and_from_stored_round_trip_for_every_actor_id_kind() {
    let admin = |subject: &str| {
        Actor::from_identity(
            &Identity::new(GuardName::new("admin").unwrap(), subject, "test").unwrap(),
        )
    };
    for (kind, subject) in [
        (ActorIdKind::BigInt, "42"),
        (ActorIdKind::Uuid, "67e55044-10b1-426f-9247-bb680e5fe0c8"),
        (ActorIdKind::Varchar(8), "alice"),
    ] {
        let actor = admin(subject);
        let stamp = actor.stamp(kind).unwrap();
        let restored = Actor::from_stored(&stamp.actor_type, &stamp.id).unwrap();
        assert_eq!(restored, actor, "{kind:?}");
    }
}

#[test]
fn from_stored_with_empty_type_restores_system() {
    for id in [
        ActorIdValue::Int(7),
        ActorIdValue::Uuid(uuid::Uuid::parse_str("67e55044-10b1-426f-9247-bb680e5fe0c8").unwrap()),
        ActorIdValue::Int(0),
    ] {
        assert_eq!(Actor::from_stored("", &id), Ok(Actor::system()));
    }
}

#[test]
fn from_stored_with_zero_id_restores_anonymous() {
    for id in [
        ActorIdKind::BigInt.zero(),
        ActorIdKind::Uuid.zero(),
        ActorIdKind::Varchar(8).zero(),
    ] {
        assert_eq!(
            Actor::from_stored("webhook", &id),
            Ok(Actor::anonymous("webhook").unwrap())
        );
    }
}

#[test]
fn from_stored_with_invalid_type_returns_invalid_actor_type() {
    assert_eq!(
        Actor::from_stored("Not-Valid", &ActorIdValue::Int(1)),
        Err(AuditError::InvalidActorType)
    );
}

#[test]
fn audit_config_defaults_to_bigint_and_rejects_invalid_values() {
    let repository = ConfigLoader::testing().load().unwrap();
    let config = repository.config::<AuditConfig>().unwrap();
    assert_eq!(config.actor_id_kind(), ActorIdKind::BigInt);

    let repository = ConfigLoader::testing()
        .with_default("audit.actor_id_type", "uuid")
        .unwrap()
        .with_override("audit.actor_id_type", "varchar")
        .unwrap()
        .with_override("audit.actor_id_length", "36")
        .unwrap()
        .load()
        .unwrap();
    let config = repository.config::<AuditConfig>().unwrap();
    assert_eq!(config.actor_id_kind(), ActorIdKind::Varchar(36));

    for (key, value) in [
        ("audit.actor_id_type", "integer-secret"),
        ("audit.actor_id_length", "0"),
        ("audit.actor_id_length", "256"),
    ] {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        let error = repository.config::<AuditConfig>().unwrap_err().to_string();
        assert!(!error.contains("integer-secret"), "{error}");
    }
}

/// 返回 `AppErr` 的命令与 Task 里 `Actor::new(..)?` 直接可用，不合规则的 actor 是 400 `invalid_actor`。
fn actor_of(actor_type: &str, id: &str) -> Result<Actor, crate::AppErr> {
    Ok(Actor::new(actor_type, id)?)
}

#[test]
fn an_invalid_actor_is_a_settled_bad_request() {
    use crate::{CallFailure, FailureClass, StatusCode};
    assert!(actor_of("system", "importer").is_ok());
    assert!(actor_of("System", "importer").is_ok());
    for (actor_type, id) in [("Bad-Type", "importer"), ("system", "")] {
        let error = actor_of(actor_type, id).unwrap_err();
        assert_eq!(error.status(), StatusCode::BAD_REQUEST);
        assert_eq!(error.code(), Some("invalid_actor"));
    }
    assert_eq!(
        AuditError::ActorIdMismatch(ActorIdKind::Uuid).class(),
        FailureClass::Settled
    );
}

#[test]
fn an_impersonated_identity_preserves_dual_principals_and_stamps_operator() {
    let user = GuardName::new("user").unwrap();
    let operator = Identity::new(user.clone(), "1", "session").unwrap();
    let target = Identity::new(user, "2", "session")
        .unwrap()
        .with_impersonator(operator)
        .unwrap();
    let actor = Actor::from_identity(&target);
    assert_eq!(
        (actor.entity_type(), actor.entity_id()),
        ("user", Some("2"))
    );
    let imp = actor
        .impersonator()
        .expect("impersonator should be preserved");
    assert_eq!((imp.entity_type(), imp.id()), ("user", "1"));
    let stamp = actor.effective_stamp(ActorIdKind::BigInt).unwrap();
    assert_eq!(stamp.actor_type.as_ref(), "user");
    assert_eq!(stamp.id, ActorIdValue::Int(1));
}

#[test]
fn dual_principal_actor_and_authz_audit_events_capture_full_chain() {
    use crate::auth::{
        AuthContext, AuthzDecision, AuthzRequest, DenyReason, EntityUid, PrincipalUid,
    };

    let service = PrincipalUid::new("Service", "billing").unwrap();
    let initiator = PrincipalUid::new("AdminUser", "42").unwrap();
    let impersonator = PrincipalUid::new("AdminUser", "1").unwrap();
    let ctx = AuthContext::new()
        .with_tenant("t-1")
        .with_on_behalf_of(initiator.clone())
        .with_impersonator(impersonator.clone())
        .with_credential_id("cred-9")
        .with_request_id("req-99");

    let actor = Actor::from_principal_with_context(&service, &ctx).unwrap();
    assert_eq!(actor.entity_type(), "Service");
    assert_eq!(actor.entity_id(), Some("billing"));
    assert_eq!(actor.on_behalf_of(), Some(&initiator));
    assert_eq!(actor.impersonator(), Some(&impersonator));
    assert_eq!(actor.credential_id(), Some("cred-9"));

    let record = EntityUid::new("Record", "100").unwrap();
    let req = AuthzRequest::new(service.clone(), "Record::Delete")
        .with_resource(record.clone(), Default::default())
        .with_context(ctx);

    let allow = AuthzDecision::allow(vec!["svc-del".to_owned()], 21);
    let allow_evt = AuthzDecisionEvent::from_request_and_decision(&req, &allow);
    assert_eq!(allow_evt.kind, AUDIT_KIND_AUTHZ_DECISION);
    assert_eq!(allow_evt.outcome, AuthzDecisionOutcome::Allow);
    assert_eq!(allow_evt.on_behalf_of, Some(initiator.clone()));
    assert_eq!(allow_evt.impersonator, Some(impersonator.clone()));
    assert_eq!(allow_evt.request_id.as_deref(), Some("req-99"));

    let deny = AuthzDecision::deny(
        vec!["forbid-1".to_owned()],
        DenyReason::ExplicitForbid {
            policy_ids: vec!["forbid-1".to_owned()],
        },
        19,
    );
    let deny_evt = AuthzDecisionEvent::from_request_and_decision(&req, &deny);
    assert_eq!(deny_evt.outcome, AuthzDecisionOutcome::Deny);
    assert_eq!(deny_evt.reason_code, "auth.explicit_forbid");

    let err = AuthzDecision::eval_error(vec!["missing attr".to_owned()], 14);
    let err_evt = AuthzDecisionEvent::from_request_and_decision(&req, &err);
    assert_eq!(err_evt.outcome, AuthzDecisionOutcome::EvaluationError);
    assert_eq!(err_evt.reason_code, "auth.eval_error");

    assert_eq!(
        AuthzChangeEvent::new(AuthzChangeKind::EdgeGranted, &actor, record.clone(), "   "),
        Err(AuditError::EmptyReason)
    );
    let change = AuthzChangeEvent::new(
        AuthzChangeKind::EdgeGranted,
        &actor,
        record,
        "grant ops editor",
    )
    .unwrap()
    .with_after(serde_json::json!({"role": "ops_editor"}));
    assert_eq!(change.kind, AUDIT_KIND_AUTHZ_CHANGE);
    assert_eq!(change.actor_type, "Service");
    assert_eq!(change.impersonator, Some(impersonator));
    assert_eq!(change.on_behalf_of, Some(initiator));
}

#[test]
fn authz_decision_event_forwards_context_metadata_and_keeps_serde_compat() {
    use crate::auth::{AttrValue, AuthContext, AuthzDecision, AuthzRequest, PrincipalUid};

    let principal = PrincipalUid::new("Employee", "42").unwrap();
    let ctx = AuthContext::new()
        .with_auth_scheme("mesh_delegated")
        .with_credential_id("pat_123")
        .with_metadata("via_app", "gw-tg");
    let req = AuthzRequest::new(principal.clone(), "Order::View").with_context(ctx);
    let decision = AuthzDecision::allow(vec!["allow-order-view".to_owned()], 12);

    let event = AuthzDecisionEvent::from_request_and_decision(&req, &decision);
    assert_eq!(
        event.metadata.get("via_app"),
        Some(&AttrValue::String("gw-tg".to_owned()))
    );

    let json = serde_json::to_value(&event).unwrap();
    assert_eq!(json["metadata"]["via_app"], serde_json::json!("gw-tg"));
    let roundtrip: AuthzDecisionEvent = serde_json::from_value(json).unwrap();
    assert_eq!(roundtrip, event);

    // 空 metadata 序列化时省略，且旧版不含 metadata 字段的 JSON 可无损反序列化。
    let empty_req = AuthzRequest::new(principal, "Order::View");
    let empty_event = AuthzDecisionEvent::from_request_and_decision(&empty_req, &decision);
    let empty_json = serde_json::to_value(&empty_event).unwrap();
    assert!(empty_json.get("metadata").is_none());
    let decoded: AuthzDecisionEvent = serde_json::from_value(empty_json).unwrap();
    assert!(decoded.metadata.is_empty());
}
