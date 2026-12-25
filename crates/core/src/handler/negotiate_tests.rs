use super::negotiate::Accepts;
use crate::handler::AppErr;
use crate::http::StatusCode;
use crate::http::body::Body;
use crate::http::extract::FromRequestParts;
use crate::http::extract::Request;
use crate::http::response::IntoResponse;

const OFFERED: [&str; 2] = ["application/json", "text/csv"];

fn pick(header: Option<&str>) -> Result<&'static str, AppErr> {
    Accepts::new(header).negotiate(&OFFERED)
}

#[test]
fn q_values_rank_the_offered_types() {
    assert_eq!(
        pick(Some("text/csv;q=0.9, application/json;q=0.5")).unwrap(),
        "text/csv"
    );
    assert_eq!(
        pick(Some("text/csv, application/json;q=0.5")).unwrap(),
        "text/csv"
    );
    assert_eq!(
        pick(Some("application/json;q=0.1, text/csv;q=0.2")).unwrap(),
        "text/csv"
    );
}

#[test]
fn equal_q_keeps_the_server_order() {
    assert_eq!(
        pick(Some("text/csv, application/json")).unwrap(),
        "application/json"
    );
    assert_eq!(pick(Some("*/*")).unwrap(), "application/json");
}

#[test]
fn wildcards_match_and_specific_ranges_override_them() {
    assert_eq!(pick(Some("text/*")).unwrap(), "text/csv");
    assert_eq!(pick(Some("*/*;q=0.1, text/csv")).unwrap(), "text/csv");
    assert_eq!(pick(Some("*/*, application/json;q=0")).unwrap(), "text/csv");
    assert_eq!(pick(Some("TEXT/CSV; charset=utf-8")).unwrap(), "text/csv");
}

#[test]
fn missing_or_blank_header_takes_the_first_offer() {
    assert_eq!(pick(None).unwrap(), "application/json");
    assert_eq!(pick(Some("  ")).unwrap(), "application/json");
}

#[tokio::test]
async fn nothing_acceptable_is_406_not_acceptable() {
    for header in [
        "image/png",
        "application/json;q=0, text/csv;q=0",
        "garbage",
        "*/*;q=0",
    ] {
        let error = pick(Some(header)).unwrap_err();
        assert_eq!(error.status(), StatusCode::NOT_ACCEPTABLE, "{header}");
        assert_eq!(error.code(), Some("not_acceptable"));
        assert_eq!(error.into_response().status(), StatusCode::NOT_ACCEPTABLE);
    }
    assert_eq!(
        Accepts::new(None).negotiate(&[]).unwrap_err().status(),
        StatusCode::NOT_ACCEPTABLE
    );
}

#[tokio::test]
async fn extractor_joins_repeated_accept_headers() {
    let request = Request::builder()
        .header("accept", "image/png")
        .header("accept", "text/csv")
        .body(Body::empty())
        .unwrap();
    let (mut parts, _) = request.into_parts();
    let accepts = Accepts::from_request_parts(&mut parts, &()).await.unwrap();
    assert_eq!(accepts.negotiate(&OFFERED).unwrap(), "text/csv");
    let (mut parts, _) = Request::new(Body::empty()).into_parts();
    let accepts = Accepts::from_request_parts(&mut parts, &()).await.unwrap();
    assert_eq!(accepts.negotiate(&OFFERED).unwrap(), "application/json");
}

#[test]
fn offered_parameters_are_ignored_when_matching() {
    let accepts = Accepts::new(Some("text/html"));
    assert_eq!(
        accepts
            .negotiate(&["application/json", "text/html; charset=utf-8"])
            .unwrap(),
        "text/html; charset=utf-8"
    );
    assert_eq!(
        Accepts::new(Some("text/*;q=0.5, application/json;q=0.1"))
            .negotiate(&["application/json", "text/html;charset=utf-8"])
            .unwrap(),
        "text/html;charset=utf-8"
    );
}
