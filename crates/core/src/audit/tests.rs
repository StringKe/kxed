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
fn audit_config_defaults_to_bigint_and_rejects_invalid_values() {
    let repository = ConfigLoader::testing().load().unwrap();
    let config = repository.section::<AuditConfig>().unwrap();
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
    let config = repository.section::<AuditConfig>().unwrap();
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
        let error = repository.section::<AuditConfig>().unwrap_err().to_string();
        assert!(!error.contains("integer-secret"), "{error}");
    }
}
