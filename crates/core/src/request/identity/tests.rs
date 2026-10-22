use super::*;

fn user() -> GuardName {
    GuardName::new("user").unwrap()
}

#[test]
fn authentication_session_is_bounded_redacted_and_part_of_identity() {
    let identity = Identity::new(user(), "alice", "fly").unwrap();
    assert_eq!(identity.guard(), "user");
    assert_ne!(
        identity,
        Identity::new(GuardName::new("admin").unwrap(), "alice", "fly").unwrap()
    );
    let session = identity
        .clone()
        .with_auth_session("confidential-session-token")
        .unwrap();
    assert_ne!(identity, session);
    assert_eq!(session.auth_session(), Some("confidential-session-token"));
    assert!(!format!("{session:?}").contains("confidential-session-token"));
    assert!(identity.clone().with_auth_session("").is_err());
    assert!(identity.with_auth_session("x".repeat(257)).is_err());
}

#[test]
fn clone_reuses_identity_allocations_and_metadata_is_bounded() {
    let identity = Identity::new(user(), "subject", "bearer")
        .unwrap()
        .with_tenant("tenant")
        .unwrap()
        .with_metadata([("role", "admin")])
        .unwrap();
    let cloned = identity.clone();
    assert!(Arc::ptr_eq(&identity.subject, &cloned.subject));
    assert!(Arc::ptr_eq(&identity.metadata, &cloned.metadata));
    assert_eq!(cloned.metadata("role"), Some("admin"));

    let entries = (0..=MAX_IDENTITY_METADATA_ENTRIES)
        .map(|index| (format!("key-{index}"), String::from("value")));
    assert_eq!(
        Identity::new(user(), "subject", "bearer")
            .unwrap()
            .with_metadata(entries),
        Err(IdentityError::TooManyMetadataEntries)
    );
    let long_key = "k".repeat(MAX_IDENTITY_METADATA_KEY_BYTES + 1);
    assert!(matches!(
        Identity::new(user(), "subject", "bearer")
            .unwrap()
            .with_metadata([(long_key, String::from("value"))]),
        Err(IdentityError::TooLong {
            field: "metadata key",
            ..
        })
    ));
}

#[test]
fn an_impersonated_identity_names_its_operator_and_cannot_nest() {
    let operator = Identity::new(user(), "1", "session").unwrap();
    let target = Identity::new(user(), "2", "session").unwrap();
    let acting = target.clone().with_impersonator(operator.clone()).unwrap();
    assert_eq!(acting.impersonator(), Some(&operator));
    assert_ne!(acting, target);
    assert_eq!(
        Identity::new(user(), "3", "session")
            .unwrap()
            .with_impersonator(acting.clone()),
        Err(IdentityError::NestedImpersonation)
    );
    assert_eq!(acting.for_task().impersonator(), None);
}

#[test]
fn the_same_subject_under_two_guards_is_two_uids() {
    let user = Identity::new(user(), "42", "bearer").unwrap();
    let staff = Identity::new(GuardName::new("staff").unwrap(), "42", "bearer").unwrap();
    assert_eq!(user.uid(), crate::Uid::from("user:42"));
    assert_ne!(user.uid(), staff.uid());
    assert_eq!(staff.uid(), crate::Uid::of(staff.guard(), "42"));
}
