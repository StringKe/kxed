//! 未登录缺字段请求的状态码、空 body 的字段默认值与非法 `Last-Event-ID` 的 `/_rpc` 和 REST HTTP 集成测试。

use crate::support::{as_user, body_json, boot, get, post, send};
use kxed_core::http::{Body, Request, StatusCode};
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{mutation, query};
use serde::{Deserialize, Serialize};
use serde_json::json;

fn default_page() -> u32 {
    7
}

#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate, utoipa::ToSchema,
)]
pub struct FilterDefaults {
    #[serde(default = "default_page")]
    #[garde(range(min = 1))]
    pub page: u32,
    #[serde(default)]
    #[garde(skip)]
    pub tag: Option<String>,
}

#[query(name = "test.filter_defaults", public, get = "/api/filter-defaults")]
async fn filter_defaults(_ctx: &AppCtx, input: FilterDefaults) -> Result<FilterDefaults, AppErr> {
    Ok(input)
}

#[mutation(
    name = "test.filter_defaults_post",
    public,
    post = "/api/filter-defaults"
)]
async fn filter_defaults_post(
    _ctx: &AppCtx,
    input: FilterDefaults,
) -> Result<FilterDefaults, AppErr> {
    Ok(input)
}

#[tokio::test]
async fn p1_01_unauthenticated_missing_fields_return_401_while_preserving_426_and_415() {
    let mut running = boot(3, 2).await;
    let anon = running.http().unwrap();
    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");

    for payload in ["{}", ""] {
        let reply = post(&anon, "test.echo", &[], payload).await;
        assert_eq!(reply.0, StatusCode::UNAUTHORIZED, "{}", reply.2);
        assert!(
            !reply.2.contains("text"),
            "must not leak field: {}",
            reply.2
        );
    }

    let rest_anon = send(
        &anon,
        Request::post("/api/items")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(rest_anon.0, StatusCode::UNAUTHORIZED, "{}", rest_anon.2);

    let stale = post(&anon, "test.echo", &[("x-kxed-api", "1")], "{}").await;
    assert_eq!(stale.0, StatusCode::UPGRADE_REQUIRED, "{}", stale.2);
    assert_eq!(body_json(&stale)["error"], "rpc_upgrade_required");

    let bad_media = send(
        &anon,
        Request::post("/_rpc/test.echo")
            .header("content-type", "text/plain")
            .body(Body::from("hi"))
            .unwrap(),
    )
    .await;
    assert_eq!(bad_media.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);

    let authed_missing = post(&ann, "test.echo", &[], "{}").await;
    assert_eq!(authed_missing.0, StatusCode::BAD_REQUEST);
    assert_eq!(body_json(&authed_missing)["error"], "invalid_json");

    let rest_authed_missing = send(
        &ann,
        Request::post("/api/items")
            .header("content-type", "application/json")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from("{}"))
            .unwrap(),
    )
    .await;
    assert_eq!(rest_authed_missing.0, StatusCode::BAD_REQUEST);

    let authed_invalid = post(&ann, "test.echo", &[], r#"{"text":""}"#).await;
    assert_eq!(authed_invalid.0, StatusCode::UNPROCESSABLE_ENTITY);

    let authed_ok = post(&ann, "test.echo", &[], r#"{"text":"ok"}"#).await;
    assert_eq!(authed_ok.0, StatusCode::OK);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn p1_06_empty_body_fills_optional_struct_defaults_across_rpc_and_rest() {
    let mut running = boot(1, 1).await;
    let anon = running.http().unwrap();
    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");
    let expected = json!({ "page": 7, "tag": null });

    for body in ["", "{}"] {
        let rpc = post(&anon, "test.filter_defaults", &[], body).await;
        assert_eq!(rpc.0, StatusCode::OK, "{}", rpc.2);
        assert_eq!(body_json(&rpc), expected);
    }

    for body in ["", "{}"] {
        let rest_post = send(
            &anon,
            Request::post("/api/filter-defaults")
                .header("content-type", "application/json")
                .body(Body::from(body))
                .unwrap(),
        )
        .await;
        assert_eq!(rest_post.0, StatusCode::OK, "{}", rest_post.2);
        assert_eq!(body_json(&rest_post), expected);
    }

    let rest_get = get(&anon, "/api/filter-defaults", &[]).await;
    assert_eq!(rest_get.0, StatusCode::OK, "{}", rest_get.2);
    assert_eq!(body_json(&rest_get), expected);

    let rest_url_input = send(
        &anon,
        Request::post("/api/filter-defaults?tag=historic")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(rest_url_input.0, StatusCode::OK, "{}", rest_url_input.2);
    assert_eq!(
        body_json(&rest_url_input),
        json!({ "page": 7, "tag": "historic" })
    );

    for bad_body in ["null", r#"["not-a-number"]"#] {
        let rpc_rejected = post(&anon, "test.filter_defaults", &[], bad_body).await;
        assert_eq!(rpc_rejected.0, StatusCode::BAD_REQUEST, "{bad_body}");
        assert_eq!(body_json(&rpc_rejected)["error"], "invalid_json");

        let rest_rejected = send(
            &anon,
            Request::post("/api/filter-defaults")
                .header("content-type", "application/json")
                .body(Body::from(bad_body))
                .unwrap(),
        )
        .await;
        assert_eq!(rest_rejected.0, StatusCode::BAD_REQUEST, "{bad_body}");
        assert_eq!(body_json(&rest_rejected)["error"], "invalid_json");
    }

    let rest_url_null_rejected = send(
        &anon,
        Request::post("/api/filter-defaults?tag=historic")
            .header("content-type", "application/json")
            .body(Body::from("null"))
            .unwrap(),
    )
    .await;
    assert_eq!(rest_url_null_rejected.0, StatusCode::BAD_REQUEST);
    assert_eq!(body_json(&rest_url_null_rejected)["error"], "invalid_json");

    let required_empty = post(&ann, "test.echo", &[], "").await;
    assert_eq!(required_empty.0, StatusCode::BAD_REQUEST);
    assert_eq!(body_json(&required_empty)["error"], "invalid_json");

    for body in ["", "null", "{}"] {
        let unit = post(&anon, "test.ping", &[], body).await;
        assert_eq!(unit.0, StatusCode::OK, "{}", unit.2);
    }
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn p1_05_non_reliable_procedures_ignore_last_event_id_header() {
    let mut running = boot(1, 1).await;
    let anon = running.http().unwrap();
    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");

    for header in ["abc", "-1", ""] {
        let value_rpc = post(&anon, "test.ping", &[("last-event-id", header)], "").await;
        assert_eq!(value_rpc.0, StatusCode::OK, "{header}: {}", value_rpc.2);

        let value_rest = get(&anon, "/api/items/42", &[("last-event-id", header)]).await;
        assert_eq!(value_rest.0, StatusCode::OK, "{header}: {}", value_rest.2);

        let non_reliable_rpc = post(&ann, "test.ticks", &[("last-event-id", header)], "null").await;
        assert_eq!(non_reliable_rpc.0, StatusCode::OK, "{header}");

        let non_reliable_rest =
            get(&ann, "/api/items/5/events", &[("last-event-id", header)]).await;
        assert_eq!(non_reliable_rest.0, StatusCode::OK, "{header}");
    }
    running.shutdown().await.unwrap();
}
