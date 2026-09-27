use axum::http::StatusCode;
use axum::response::IntoResponse;
use kxed_core::{AppErr, Reject};

#[test]
fn every_reject_maps_to_one_http_status() {
    let cases = [
        (Reject::Busy, StatusCode::SERVICE_UNAVAILABLE),
        (Reject::Closed, StatusCode::SERVICE_UNAVAILABLE),
        (Reject::PeerDead, StatusCode::SERVICE_UNAVAILABLE),
        (Reject::NoRoute, StatusCode::NOT_FOUND),
        (Reject::TooLarge, StatusCode::PAYLOAD_TOO_LARGE),
        (Reject::Encode, StatusCode::INTERNAL_SERVER_ERROR),
    ];
    for (reject, status) in cases {
        assert_eq!(AppErr::from(reject).status(), status, "{reject:?}");
        assert_eq!(
            AppErr::from(reject).into_response().status(),
            status,
            "{reject:?}"
        );
    }
}
