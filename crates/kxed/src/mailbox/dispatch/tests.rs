use super::*;

#[test]
fn only_never_delivered_outcomes_reroute_to_other_peers() {
    for error in [AskError::Closed, AskError::PeerDead, AskError::NoRoute] {
        assert!(error.is_never_delivered(), "{error:?}");
    }
    for error in [
        AskError::Busy,
        AskError::Overloaded,
        AskError::Timeout,
        AskError::Interrupted,
        AskError::TooLarge,
        AskError::Handler(Bytes::new()),
    ] {
        assert!(!error.is_never_delivered(), "{error:?}");
    }
    for error in [AskError::Busy, AskError::Overloaded] {
        let app = AppErr::from(dispatch_error_from_ask(error));
        assert_eq!(app.status(), StatusCode::SERVICE_UNAVAILABLE);
    }
}

#[test]
fn a_dispatch_cut_at_the_receiver_limit_is_a_gateway_timeout() {
    let error = AskError::Handler(Bytes::from_static(DISPATCH_TIMEOUT_PAYLOAD));
    assert!(!error.is_never_delivered());
    assert_eq!(
        AppErr::from(dispatch_error_from_ask(error)).status(),
        StatusCode::GATEWAY_TIMEOUT
    );
}
