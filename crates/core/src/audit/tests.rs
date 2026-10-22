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
        Actor::anonymous("x".repeat(33)),
        Err(AuditError::InvalidActorType)
    );
    assert_eq!(Actor::new("api", ""), Err(AuditError::InvalidActorId));
    assert_eq!(Actor::new("api", "7").unwrap().id(), Some("7"));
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
    for (actor_type, id) in [("System", "importer"), ("system", "")] {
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
fn an_impersonated_identity_is_recorded_as_its_operator() {
    let user = GuardName::new("user").unwrap();
    let operator = Identity::new(user.clone(), "1", "session").unwrap();
    let target = Identity::new(user, "2", "session")
        .unwrap()
        .with_impersonator(operator)
        .unwrap();
    let actor = Actor::from_identity(&target);
    assert_eq!((actor.actor_type(), actor.id()), ("user", Some("1")));
}
