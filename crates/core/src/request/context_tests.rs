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

    assert!(RequestContext::new("plain", AppState::default())
        .cancellation()
        .is_none());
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
