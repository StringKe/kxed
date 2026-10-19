use super::*;
use crate::handler::{ValidationMessages, CUSTOM_RULE, VALIDATION_FAILED};
use axum::body::{to_bytes, Body};
use axum::http::HeaderMap;
use axum::response::IntoResponse;
use std::sync::Arc;

#[derive(Debug, serde::Deserialize, garde::Validate)]
struct Signup {
    #[garde(length(min = 3))]
    username: String,
}

#[derive(Debug, serde::Deserialize, garde::Validate)]
struct Order {
    #[garde(range(min = 1, max = 9))]
    quantity: u32,
    #[garde(prefix("ORD-"))]
    reference: String,
    #[garde(custom(not_reserved))]
    coupon: String,
}

fn not_reserved(value: &str, _: &()) -> garde::Result {
    if value == "admin" {
        return Err(garde::Error::new("coupon-reserved"));
    }
    Ok(())
}

fn request(content_type: Option<&str>, body: &'static str) -> Request {
    let mut builder = Request::builder().method("POST").uri("/?username=ab");
    if let Some(content_type) = content_type {
        builder = builder.header("content-type", content_type);
    }
    builder.body(Body::from(body)).unwrap()
}

async fn json(
    content_type: Option<&str>,
    body: &'static str,
) -> Result<String, ValidationRejection> {
    Valid::<Json<Signup>>::from_request(request(content_type, body), &())
        .await
        .map(|Valid(Json(signup))| signup.username)
}

async fn body_of(rejection: ValidationRejection) -> serde_json::Value {
    let body = to_bytes(rejection.into_response().into_body(), usize::MAX)
        .await
        .unwrap();
    serde_json::from_slice(&body).unwrap()
}

#[tokio::test]
async fn json_maps_parse_media_type_and_validation_failures() {
    assert_eq!(
        json(Some("application/json"), r#"{"username":"alice"}"#)
            .await
            .unwrap(),
        "alice"
    );
    let syntax = json(Some("application/json"), "{").await.unwrap_err();
    assert_eq!(
        (syntax.status(), syntax.code()),
        (StatusCode::BAD_REQUEST, Some("invalid_json"))
    );
    assert!(syntax.violations().is_empty());
    let media = json(None, r#"{"username":"alice"}"#).await.unwrap_err();
    assert_eq!(
        (media.status(), media.code()),
        (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Some("unsupported_media_type")
        )
    );
    let invalid = json(Some("application/json"), r#"{"username":"al"}"#)
        .await
        .unwrap_err();
    assert_eq!(
        (invalid.status(), invalid.code()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some(VALIDATION_FAILED))
    );
    assert_eq!(invalid.app_err().field_errors()[0].0, "username");
    let body = body_of(invalid).await;
    assert_eq!(
        body["fields"]["username"][0], "length is lower than 3",
        "{body}"
    );
    assert_eq!(body["violations"][0]["rule"], "length_min", "{body}");
    assert_eq!(body["violations"][0]["params"]["min"], "3", "{body}");
}

#[tokio::test]
async fn violations_carry_rule_codes_params_and_english_messages() {
    let request = request(
        Some("application/json"),
        r#"{"quantity":12,"reference":"42","coupon":"admin"}"#,
    );
    let rejection = Valid::<Json<Order>>::from_request(request, &())
        .await
        .unwrap_err();
    let mut seen: Vec<_> = rejection
        .violations()
        .iter()
        .map(|violation| (violation.field(), violation.rule(), violation.message()))
        .collect();
    seen.sort();
    assert_eq!(
        seen,
        vec![
            ("coupon", CUSTOM_RULE, "coupon-reserved"),
            ("quantity", "range_max", "greater than 9"),
            ("reference", "prefix", "value does not begin with \"ORD-\""),
        ]
    );
    let prefix = rejection
        .violations()
        .iter()
        .find(|violation| violation.field() == "reference")
        .unwrap();
    assert_eq!(prefix.param("pattern"), Some("ORD-"));
    let error = AppErr::from(rejection);
    assert_eq!(error.field_errors().len(), 3);
    assert_eq!(error.violations().len(), 3);
}

#[tokio::test]
async fn a_question_mark_into_app_err_keeps_the_violations_in_the_response() {
    let rejection = json(Some("application/json"), r#"{"username":"al"}"#)
        .await
        .unwrap_err();
    let response = AppErr::from(rejection).into_response();
    let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
    let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
    assert_eq!(body["violations"][0]["rule"], "length_min", "{body}");
    assert_eq!(
        body["fields"]["username"][0], "length is lower than 3",
        "{body}"
    );
}

#[test]
fn validation_error_of_a_plain_garde_report_has_custom_violations() {
    let report = garde::Validate::validate(&Signup {
        username: "al".to_owned(),
    })
    .unwrap_err();
    let error = validation_error(&report);
    assert_eq!(error.code(), Some(VALIDATION_FAILED));
    assert_eq!(error.violations()[0].field(), "username");
    assert_eq!(error.violations()[0].rule(), CUSTOM_RULE);
}

#[test]
fn failure_reasons_become_snake_case_parameters() {
    use garde::i18n::{InvalidEmail, InvalidUrl};
    assert_eq!(rules::variant(&InvalidEmail::MissingAt), "missing_at");
    assert_eq!(
        rules::variant(&InvalidUrl::RelativeUrlWithoutBase),
        "relative_url_without_base"
    );
}

#[test]
fn messages_without_the_rule_prefix_decode_as_custom() {
    let violation = rules::decode("name".to_owned(), "\u{0}unknown\u{0}\u{0}text");
    assert_eq!(
        (violation.rule(), violation.message()),
        (CUSTOM_RULE, "\u{0}unknown\u{0}\u{0}text")
    );
}

#[test]
fn installed_messages_rewrite_every_violation_once_per_request() {
    let messages = ValidationMessages::new(|headers, violations| {
        let language = headers
            .get("accept-language")
            .and_then(|value| value.to_str().ok())
            .unwrap_or("en")
            .to_owned();
        for violation in violations.iter_mut() {
            let text = format!("{language}:{}", violation.rule());
            violation.set_message(text);
        }
    });
    let mut headers = HeaderMap::new();
    headers.insert("accept-language", "zh-CN".parse().unwrap());
    let localizer = Localizer::new(Arc::new(messages), &headers);
    let signup = Signup {
        username: "al".to_owned(),
    };
    let rejection = check(&signup, Some(localizer)).unwrap_err();
    assert_eq!(rejection.violations()[0].message(), "zh-CN:length_min");
    assert_eq!(rejection.app_err().field_errors()[0].1, "zh-CN:length_min");
}

/// handler 自己判定的唯一性错误走同一个改写入口：装了文案时按请求语言改写，没装时保留传入的文案，响应形状与 `Valid` 相同。
#[test]
fn handler_violations_are_localized_like_valid_ones() {
    let taken = || {
        let violation = FieldViolation::new("email", "unique", Vec::new(), "email is taken");
        vec![violation]
    };
    let mut headers = HeaderMap::new();
    headers.insert("accept-language", "zh-CN".parse().unwrap());
    let state = crate::plugin::AppState::default();
    let messages = ValidationMessages::new(|headers, violations| {
        let language = headers.get("accept-language").unwrap().to_str().unwrap();
        violations[0].set_message(format!("{language}:{}", violations[0].rule()));
    });
    let bare = ValidationRejection::localized(&AppCtx::new(state.clone()), &headers, taken());
    assert_eq!(bare.violations()[0].message(), "email is taken");
    state.insert("test", messages).unwrap();
    let localized = ValidationRejection::localized(&AppCtx::new(state), &headers, taken());
    assert_eq!(localized.code(), Some(VALIDATION_FAILED));
    assert_eq!(localized.violations()[0].rule(), "unique");
    assert_eq!(localized.app_err().field_errors()[0].1, "zh-CN:unique");
}

#[tokio::test]
async fn form_and_query_validate_after_parsing() {
    let form = Valid::<Form<Signup>>::from_request(
        request(Some("application/x-www-form-urlencoded"), "username=al"),
        &(),
    )
    .await
    .unwrap_err();
    assert_eq!(form.code(), Some(VALIDATION_FAILED));
    let (mut parts, _) = request(None, "").into_parts();
    let query = Valid::<Query<Signup>>::from_request_parts(&mut parts, &())
        .await
        .unwrap_err();
    assert_eq!(query.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(query.violations()[0].rule(), "length_min");
}

#[tokio::test]
async fn every_parse_failure_carries_a_code() {
    let form = Valid::<Form<Signup>>::from_request(request(None, "username=alice"), &())
        .await
        .unwrap_err();
    assert_eq!(
        (form.status(), form.code()),
        (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            Some("unsupported_media_type")
        )
    );
    let (mut parts, _) = Request::builder()
        .uri("/?name=alice")
        .body(Body::empty())
        .unwrap()
        .into_parts();
    let query = Valid::<Query<Signup>>::from_request_parts(&mut parts, &())
        .await
        .unwrap_err();
    assert_eq!(
        (query.status(), query.code()),
        (StatusCode::BAD_REQUEST, Some("invalid_query"))
    );
    let oversized = Request::builder()
        .method("POST")
        .header("content-type", "application/json")
        .body(Body::from(vec![b' '; 2 * 1024 * 1024 + 1]))
        .unwrap();
    let body = Valid::<Json<Signup>>::from_request(oversized, &())
        .await
        .unwrap_err();
    assert_eq!(
        (body.status(), body.code()),
        (StatusCode::PAYLOAD_TOO_LARGE, Some("invalid_body"))
    );
}
