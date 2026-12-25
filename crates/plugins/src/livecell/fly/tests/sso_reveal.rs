use super::sso::b64_key;
use crate::livecell::fly::sso_stateless::{StatelessSsoClaims, StatelessSsoRuntime};
use crate::livecell::{FlySsoConfig, assembly};
use kxed_core::{GuardName, SecretString};
use kxed_livecell::Viewer;
use kxed_livecell::fly::{OneTimeSecret, SecretRevealStore};
use std::time::Duration;

#[test]
fn stateless_reveal_follows_the_verified_login_and_survives_renewal() {
    let config = FlySsoConfig::enabled()
        .with_stateless(true)
        .with_cookie_key(SecretString::from(b64_key(25)));
    let guard = GuardName::new("user").unwrap();
    let runtime =
        StatelessSsoRuntime::from_config(&config, guard.clone(), false, Duration::from_secs(3600))
            .unwrap();
    let claims = StatelessSsoClaims::new("staff", 100, 200).with_tenant("east");
    let verified = |session: &str| {
        let input = claims.clone().with_session_id(session);
        runtime.unseal(&runtime.seal(&input).unwrap(), 110).unwrap()
    };
    let current = verified("one-device");
    let other = verified("other-device");
    let from_request = |value: &StatelessSsoClaims| {
        let identity = value.to_identity(guard.clone()).unwrap();
        assembly::viewer(Some(&identity))
    };
    let staff = from_request(&current);
    let store = SecretRevealStore::new();
    assert!(staff.auth_session().is_none());
    assert!(SecretRevealStore::can_reveal(&staff));
    assert!(store.put(&staff, OneTimeSecret::new("test-result")));
    assert!(store.take(&from_request(&other)).is_none());
    assert!(store.take(&staff.clone().with_tenant("west")).is_none());
    assert!(
        store
            .take(&staff.clone().with_impersonator("other"))
            .is_none()
    );
    assert!(store.take(&from_request(&claims)).is_none());
    assert!(
        store
            .take(
                &Viewer::authenticated("staff")
                    .with_guard("user")
                    .with_tenant("east")
                    .with_auth_session("one-device")
            )
            .is_none()
    );
    let renewed = current.with_renewed_at(120);
    let resumed = renewed.to_viewer("user");
    assert_eq!(staff, resumed);
    assert_ne!(staff, from_request(&other));
    assert!(!format!("{staff:?}").contains("one-device"));
    assert_eq!(store.take(&resumed).unwrap().expose(), "test-result");
    assert!(store.take(&staff).is_none());
}

#[test]
fn no_reveal_for_unbound_or_non_sso_identities() {
    let store = SecretRevealStore::new();
    let claims = StatelessSsoClaims::new("staff", 100, 200);
    for visitor in [
        claims.clone().to_viewer("user"),
        claims.with_session_id("").to_viewer("user"),
    ] {
        assert!(!SecretRevealStore::can_reveal(&visitor));
        assert!(!store.put(&visitor, OneTimeSecret::new("test-result")));
    }
    let identity = kxed_core::Identity::new(GuardName::new("user").unwrap(), "staff", "token")
        .unwrap()
        .with_metadata([("sso_session_id", "test-id")])
        .unwrap();
    assert!(!store.put(
        &assembly::viewer(Some(&identity)),
        OneTimeSecret::new("test-result")
    ));
}
