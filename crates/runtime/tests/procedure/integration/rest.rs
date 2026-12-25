//! Procedure 的原生 REST HTTP 路由投影：路径参数、Query 类型转换、JSON Body 合并、防枚举 `Found<E>`、无体 `DELETE` CSRF 保护与 `GET` SSE 订阅流。

use crate::rest_support::{
    CreateRestItem, Found, ItemFilter, OwnedItem, PatchRestItem, RestAuthorizer, RestItem,
    RestItemTable, SlugPath,
};
use crate::support::{as_user, body_json, boot, get, post, send, sse_frames};
use kxed_core::auth::Authorizer;
use kxed_core::http::{Body, Request, Router, StatusCode};
use kxed_core::{AppCtx, AppErr};
use kxed_runtime::procedure::{Id, ProcedurePlugin, Streamed, mutation, query, subscription};

#[query(name = "rest.get_item", public, get = "/api/items/{id}")]
async fn rest_get_item(_ctx: &AppCtx, input: Id<u64>) -> Result<RestItem, AppErr> {
    Ok(RestItem {
        id: input.into_inner(),
        title: "sample".to_owned(),
    })
}

#[query(name = "rest.list_items", get = "/api/items")]
async fn rest_list_items(_ctx: &AppCtx, input: ItemFilter) -> Result<String, AppErr> {
    Ok(format!(
        "p={} active={} tags={} q={}",
        input.page,
        input.active,
        input.tags.join(","),
        input.q.unwrap_or_default()
    ))
}

#[mutation(name = "rest.create_item", post = "/api/items")]
async fn rest_create_item(_ctx: &AppCtx, input: CreateRestItem) -> Result<RestItem, AppErr> {
    Ok(RestItem {
        id: 10,
        title: input.title,
    })
}

#[mutation(name = "rest.patch_item", can = "update", patch = "/api/items/{id}")]
async fn rest_patch_item(
    _ctx: &AppCtx,
    item: Found<RestItemTable>,
    input: PatchRestItem,
) -> Result<String, AppErr> {
    Ok(format!("{}:{}", item.0.id, input.title))
}

#[mutation(name = "rest.delete_item", delete = "/api/items/{id}")]
async fn rest_delete_item(_ctx: &AppCtx, input: Id<u64>) -> Result<u64, AppErr> {
    Ok(input.into_inner())
}

#[query(name = "rest.echo_slug", public, get = "/api/slugs/{slug}")]
async fn rest_echo_slug(_ctx: &AppCtx, input: SlugPath) -> Result<String, AppErr> {
    Ok(input.slug)
}

#[mutation(name = "rest.create_created", post = "/api/v2/items", status = 201)]
async fn rest_create_created(_ctx: &AppCtx, input: CreateRestItem) -> Result<RestItem, AppErr> {
    Ok(RestItem {
        id: 21,
        title: input.title,
    })
}

#[mutation(name = "rest.purge_empty", delete = "/api/v2/items/{id}", status = 204)]
async fn rest_purge_empty(_ctx: &AppCtx, _input: Id<u64>) -> Result<(), AppErr> {
    Ok(())
}

#[subscription(name = "rest.item_events", get = "/api/items/{id}/events")]
async fn rest_item_events(_ctx: &AppCtx, input: Id<u64>) -> Result<Streamed<u64>, AppErr> {
    let base = input.into_inner();
    Ok(Streamed::new(futures_util::stream::iter(
        [base, base + 1].into_iter().map(Ok),
    )))
}

#[tokio::test]
async fn public_get_route_and_rpc_endpoint_share_the_same_procedure() {
    let mut running = boot(1, 1).await;
    let anonymous = running.http().unwrap();
    let (status, _, body) = get(&anonymous, "/api/items/42", &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let via_rest: RestItem = serde_json::from_str(&body).unwrap();
    assert_eq!((via_rest.id, via_rest.title.as_str()), (42, "sample"));

    let (status, _, body) = post(&anonymous, "rest.get_item", &[], r#"{"id":42}"#).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let via_rpc: RestItem = serde_json::from_str(&body).unwrap();
    assert_eq!(via_rpc.id, 42);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn query_string_coerces_numbers_booleans_and_repeated_arrays_and_validates() {
    let mut running = boot(1, 1).await;
    let anonymous = running.http().unwrap();
    let (status, _, _) = get(&anonymous, "/api/items?page=2", &[]).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    let signed_in = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, body) = get(
        &signed_in,
        "/api/items?page=2&active=true&tags=rust&tags=web&q=hello",
        &[],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        serde_json::from_str::<String>(&body).unwrap(),
        "p=2 active=true tags=rust,web q=hello"
    );

    let (status, _, body) = get(&signed_in, "/api/items?page=0", &[]).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn post_patch_and_bound_policy_enforce_path_precedence_and_anti_enumeration() {
    let authorizer: std::sync::Arc<dyn Authorizer> = std::sync::Arc::new(RestAuthorizer);
    let mut adapters = kxed_runtime::procedure::BoundResourceAdapters::new();
    adapters.register::<OwnedItem>();
    let mut running = kxed_core::testing::PluginHarness::new()
        .state(authorizer)
        .state(adapters)
        .plugin(ProcedurePlugin::new())
        .boot_http(Router::new(), None)
        .await
        .unwrap();
    let app = running.app_state();
    let ann = as_user(running.http().unwrap(), app.clone(), "ann");

    let created = send(
        &ann,
        Request::post("/api/items")
            .header("content-type", "application/json")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(r#"{"title":"created"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(created.0, StatusCode::OK, "{}", created.2);

    // URL 路径里的 {id}=1 必须覆盖 body 中伪造的 "id": 2。
    let patched = send(
        &ann,
        Request::builder()
            .method("PATCH")
            .uri("/api/items/1")
            .header("content-type", "application/json")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(r#"{"id":2,"title":"renamed"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(patched.0, StatusCode::OK, "{}", patched.2);
    assert_eq!(
        serde_json::from_str::<String>(&patched.2).unwrap(),
        "1:renamed"
    );

    let bob = as_user(running.http().unwrap(), app.clone(), "bob");
    let patch_req = |uri: &str| {
        Request::builder()
            .method("PATCH")
            .uri(uri)
            .header("content-type", "application/json")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(r#"{"title":"x"}"#))
            .unwrap()
    };
    let refused = send(&bob, patch_req("/api/items/1")).await;
    let missing = send(&bob, patch_req("/api/items/99")).await;
    assert_eq!(refused.0, StatusCode::NOT_FOUND);
    let mut refused_body: serde_json::Value = serde_json::from_str(&refused.2).unwrap();
    let mut missing_body: serde_json::Value = serde_json::from_str(&missing.2).unwrap();
    refused_body.as_object_mut().unwrap().remove("request_id");
    missing_body.as_object_mut().unwrap().remove("request_id");
    assert_eq!(
        refused_body, missing_body,
        "anti-enumeration 404 body must match"
    );

    let sam = as_user(running.http().unwrap(), app, "sam");
    let forbidden = send(&sam, patch_req("/api/items/1")).await;
    assert_eq!(forbidden.0, StatusCode::FORBIDDEN);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn bodyless_delete_passes_same_origin_and_blocks_cross_site_cookies() {
    let mut running = boot(1, 1).await;
    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");

    let allowed = send(
        &ann,
        Request::delete("/api/items/7")
            .header("cookie", "sid=1")
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(allowed.0, StatusCode::OK, "{}", allowed.2);
    assert_eq!(allowed.2, "7");

    let cross_site = send(
        &ann,
        Request::delete("/api/items/7")
            .header("cookie", "sid=1")
            .header("sec-fetch-site", "cross-site")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(cross_site.0, StatusCode::FORBIDDEN);
    assert_eq!(body_json(&cross_site)["error"], "rpc_cross_site_denied");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn subscription_with_get_streams_sse_frames() {
    let mut running = boot(1, 1).await;
    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, headers, body) = get(&ann, "/api/items/5/events", &[]).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(headers["content-type"], "text/event-stream");
    assert_eq!(headers["x-kxed-kind"], "subscription");
    let frames = sse_frames(&body);
    let kinds: Vec<&str> = frames.iter().map(|(kind, _)| kind.as_str()).collect();
    assert_eq!(kinds, ["item", "item", "done"]);
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn bare_get_defaults_empty_object_and_decodes_percent_encoded_path_and_custom_2xx() {
    let mut running = boot(1, 1).await;
    let anonymous = running.http().unwrap();
    let (status, _, slug_body) = get(&anonymous, "/api/slugs/hello%20world", &[]).await;
    assert_eq!(status, StatusCode::OK, "{slug_body}");
    assert_eq!(
        serde_json::from_str::<String>(&slug_body).unwrap(),
        "hello world"
    );

    let ann = as_user(running.http().unwrap(), running.app_state(), "ann");
    let (status, _, bare_body) = get(&ann, "/api/items", &[]).await;
    assert_eq!(status, StatusCode::OK, "{bare_body}");
    assert_eq!(
        serde_json::from_str::<String>(&bare_body).unwrap(),
        "p=1 active=false tags= q="
    );

    let created = send(
        &ann,
        Request::post("/api/v2/items")
            .header("content-type", "application/json")
            .header("sec-fetch-site", "same-origin")
            .body(Body::from(r#"{"title":"v2"}"#))
            .unwrap(),
    )
    .await;
    assert_eq!(created.0, StatusCode::CREATED, "{}", created.2);

    let purged = send(
        &ann,
        Request::delete("/api/v2/items/21")
            .header("sec-fetch-site", "same-origin")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(purged.0, StatusCode::NO_CONTENT, "{}", purged.2);
    assert!(purged.2.is_empty(), "204 response body must be empty");
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn rest_path_params_decode_once_and_reject_invalid_utf8() {
    let mut running = boot(1, 1).await;
    let anonymous = running.http().unwrap();

    // 双重编码 `%2541` 只解码一次，得到字面 `%41` 而非 `A`。
    let (status, _, once_body) = get(&anonymous, "/api/slugs/%2541", &[]).await;
    assert_eq!(status, StatusCode::OK, "{once_body}");
    assert_eq!(serde_json::from_str::<String>(&once_body).unwrap(), "%41");

    // 非十六进制百分号序列 `%zz` 字面保留，不报错。
    let (status, _, literal_body) = get(&anonymous, "/api/slugs/%zz", &[]).await;
    assert_eq!(status, StatusCode::OK, "{literal_body}");
    assert_eq!(
        serde_json::from_str::<String>(&literal_body).unwrap(),
        "%zz"
    );

    // 解码后非合法 UTF-8 字节序列返回 400 `invalid_path`。
    let invalid = get(&anonymous, "/api/slugs/%ff", &[]).await;
    assert_eq!(invalid.0, StatusCode::BAD_REQUEST, "{}", invalid.2);
    assert_eq!(body_json(&invalid)["error"], "invalid_path");

    running.shutdown().await.unwrap();
}
