use super::*;
use axum::body::{to_bytes, Body};
use axum::routing::get;
use axum::Router;
use serde_json::{json, Value};
use tower::ServiceExt;

fn page(uri: &str) -> Result<PageQuery, AppErr> {
    PageQuery::from_uri(&uri.parse().expect("uri"))
}

fn cursor_query(uri: &str) -> Result<CursorQuery, AppErr> {
    CursorQuery::from_uri(&uri.parse().expect("uri"))
}

fn rejected_parameter(error: &AppErr) -> Option<&str> {
    assert_eq!(error.status(), StatusCode::BAD_REQUEST);
    assert_eq!(error.code(), Some(INVALID_PAGE));
    error.detail("parameter")
}

#[test]
fn pagination_defaults_to_the_first_page_of_fifteen() {
    let query = page("/notes").expect("defaults");
    assert_eq!((query.page(), query.per_page(), query.offset()), (1, 15, 0));
    let query = page("/notes?page=3&per_page=20").expect("explicit");
    assert_eq!(
        (query.page(), query.per_page(), query.offset()),
        (3, 20, 40)
    );
}

#[test]
fn pagination_rejects_out_of_range_parameters_as_invalid_page() {
    for (uri, parameter) in [
        ("/n?page=0", "page"),
        ("/n?page=-1", "page"),
        ("/n?page=abc", "page"),
        ("/n?page=1&page=2", "query"),
        ("/n?per_page=0", "per_page"),
        ("/n?per_page=101", "per_page"),
        ("/n?page=18446744073709551615&per_page=100", "page"),
    ] {
        let error = page(uri).expect_err(uri);
        assert_eq!(rejected_parameter(&error), Some(parameter), "{uri}");
    }
    assert_eq!(
        page("/n?per_page=100").expect("max").per_page(),
        MAX_PER_PAGE
    );
}

#[test]
fn pagination_meta_and_links_keep_the_other_query_parameters() {
    let query = page("/notes?q=a%20b&page=2&per_page=20").expect("query");
    let collection = Collection::paged(vec![1, 2], 45, &query);
    assert_eq!(
        serde_json::to_value(&collection).expect("json"),
        json!({
            "data": [1, 2],
            "meta": {"page": 2, "per_page": 20, "total": 45, "last_page": 3},
            "links": {
                "first": "/notes?q=a%20b&per_page=20&page=1",
                "last": "/notes?q=a%20b&per_page=20&page=3",
                "prev": "/notes?q=a%20b&per_page=20&page=1",
                "next": "/notes?q=a%20b&per_page=20&page=3",
            },
        })
    );
}

#[test]
fn pagination_past_the_last_page_is_empty_not_an_error() {
    let query = page("/notes?page=9").expect("page 9");
    let collection = Collection::<u8>::paged(Vec::new(), 30, &query);
    assert_eq!(
        collection.meta,
        PageMeta::Offset {
            page: 9,
            per_page: 15,
            total: 30,
            last_page: 2
        }
    );
    assert_eq!(collection.links.next, None);
    assert_eq!(collection.links.prev.as_deref(), Some("/notes?page=8"));

    let empty = Collection::<u8>::paged(Vec::new(), 0, &page("/notes").expect("first"));
    assert_eq!(empty.links.last.as_deref(), Some("/notes?page=1"));
    assert_eq!((empty.links.prev, empty.links.next), (None, None));
}

#[test]
fn pagination_cursor_round_trips_and_decodes_into_the_sort_types() {
    let cursor = Cursor::new(vec![json!("2026-10-13T00:00:00Z"), json!(42)]);
    let parsed = Cursor::parse(cursor.token()).expect("issued cursor parses");
    assert_eq!(parsed, cursor);
    let (at, id): (String, i64) = parsed.decode().expect("matching types");
    assert_eq!((at.as_str(), id), ("2026-10-13T00:00:00Z", 42));
    let error = parsed
        .decode::<(i64, i64)>()
        .expect_err("wrong column type");
    assert_eq!(rejected_parameter(&error), Some("after"));
    let error = parsed
        .decode::<(String, i64, i64)>()
        .expect_err("wrong arity");
    assert_eq!(rejected_parameter(&error), Some("after"));
}

#[test]
fn pagination_cursor_rejects_malformed_tokens() {
    let object = encode_token(br#"{"id":1}"#);
    let long = "A".repeat(MAX_CURSOR_BYTES + 1);
    for token in ["%%%", "e30=", object.as_str(), long.as_str()] {
        let error = Cursor::parse(token).expect_err(token);
        assert_eq!(rejected_parameter(&error), Some("after"), "{token}");
    }
    let error = cursor_query("/feed?limit=500").expect_err("limit over max");
    assert_eq!(rejected_parameter(&error), Some("limit"));
}

fn encode_token(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

#[test]
fn pagination_cursor_collection_links_to_the_next_page_only() {
    let first = cursor_query("/feed?tag=x&limit=2").expect("first page");
    assert_eq!(first.after(), None);
    let next = Cursor::new(vec![json!(7)]);
    let collection = Collection::cursored(vec!["a", "b"], Some(next.clone()), &first);
    let token = next.token();
    assert_eq!(
        serde_json::to_value(&collection).expect("json"),
        json!({
            "data": ["a", "b"],
            "meta": {"limit": 2, "next_cursor": token, "has_more": true},
            "links": {
                "first": "/feed?tag=x&limit=2",
                "last": null,
                "prev": null,
                "next": format!("/feed?tag=x&limit=2&after={token}"),
            },
        })
    );
    let second = cursor_query(&format!("/feed?tag=x&after={token}&limit=2")).expect("next page");
    assert_eq!(second.after(), Some(&next));
    let last = Collection::<&str>::cursored(Vec::new(), None, &second);
    assert_eq!(
        last.meta,
        PageMeta::Cursor {
            limit: 2,
            next_cursor: None,
            has_more: false
        }
    );
    assert_eq!(last.links.first.as_deref(), Some("/feed?tag=x&limit=2"));
}

#[test]
fn pagination_collection_deserializes_both_meta_shapes() {
    let query = cursor_query("/feed").expect("query");
    let cursored = Collection::cursored(vec![1], Some(Cursor::new(vec![json!(1)])), &query);
    let json = serde_json::to_string(&cursored).expect("serialize");
    assert_eq!(
        serde_json::from_str::<Collection<i32>>(&json).expect("cursor"),
        cursored
    );
    let paged = Collection::paged(vec![1], 1, &page("/n").expect("page"));
    let json = serde_json::to_string(&paged).expect("serialize");
    assert_eq!(
        serde_json::from_str::<Collection<i32>>(&json).expect("offset"),
        paged
    );
    let mapped = paged.map(|value| value * 10);
    assert_eq!(mapped.data, vec![10]);
}

async fn notes(query: PageQuery) -> Collection<u64> {
    Collection::paged(vec![query.offset()], 100, &query)
}

async fn call(router: Router, uri: &str) -> (StatusCode, Value) {
    let response = router
        .oneshot(
            axum::http::Request::get(uri)
                .body(Body::empty())
                .expect("request"),
        )
        .await
        .expect("infallible");
    let status = response.status();
    let body = to_bytes(response.into_body(), 64 * 1024)
        .await
        .expect("body");
    (status, serde_json::from_slice(&body).expect("json body"))
}

#[tokio::test]
async fn pagination_extractor_links_use_the_path_the_client_requested() {
    let router = Router::new().nest("/api", Router::new().route("/notes", get(notes)));
    let (status, body) = call(router.clone(), "/api/notes?page=2&per_page=10").await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["data"], json!([10]));
    assert_eq!(
        body["links"]["next"],
        json!("/api/notes?per_page=10&page=3")
    );

    let (status, body) = call(router, "/api/notes?per_page=1000").await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(body["error"], json!("invalid_page"));
    assert_eq!(body["details"]["parameter"], json!("per_page"));
}

#[test]
fn sort_direction_and_dead_letter_page_preserve_wire_contract() {
    assert_eq!(SortDirection::default(), SortDirection::Asc);
    assert_eq!(SortDirection::Ascending, SortDirection::Asc);
    assert_eq!(SortDirection::Descending, SortDirection::Desc);
    assert_eq!(SortDirection::Asc.as_str(), "asc");
    assert_eq!(SortDirection::Desc.aria_sort(), "descending");
    assert_eq!(SortDirection::Asc.reversed(), SortDirection::Desc);
    assert_eq!(SortDirection::parse("ASCENDING"), Some(SortDirection::Asc));
    assert_eq!(SortDirection::parse("desc"), Some(SortDirection::Desc));
    assert_eq!(SortDirection::parse("invalid"), None);

    assert_eq!(
        serde_json::to_string(&SortDirection::Asc).unwrap(),
        "\"asc\""
    );
    assert_eq!(
        serde_json::from_str::<SortDirection>("\"ascending\"").unwrap(),
        SortDirection::Asc
    );
    assert_eq!(
        serde_json::from_str::<SortDirection>("\"descending\"").unwrap(),
        SortDirection::Desc
    );

    let page: DeadLetterPage<u32> = DeadLetterPage::default();
    assert_eq!(
        serde_json::to_value(&page).unwrap(),
        json!({"letters": [], "next": null})
    );
}

#[test]
fn filter_op_and_match_round_trip_and_report_properties() {
    for op in FilterOp::all() {
        assert_eq!(FilterOp::parse(op.as_str()), Some(op));
        assert_eq!(
            FilterOp::parse(&format!(" {} ", op.as_str().to_ascii_uppercase())),
            Some(op)
        );
        let serialized = serde_json::to_value(op).unwrap();
        assert_eq!(serialized, json!(op.as_str()));
        assert_eq!(serde_json::from_value::<FilterOp>(serialized).unwrap(), op);
        assert!(op.i18n_key().starts_with("sdui-filter-op-"));
    }
    assert_eq!(FilterOp::parse("unknown"), None);
    assert!(FilterOp::Prefix.is_fuzzy() && FilterOp::Contains.is_fuzzy());
    assert!(!FilterOp::Eq.is_fuzzy());
    assert!(FilterOp::Eq.is_index_friendly() && FilterOp::Prefix.is_index_friendly());
    assert!(!FilterOp::Contains.is_index_friendly());
    assert!(!FilterOp::IsNull.requires_value() && !FilterOp::IsNotNull.requires_value());
    assert!(FilterOp::Eq.requires_value() && FilterOp::Between.requires_range());
    assert!(!FilterOp::Eq.requires_range());

    assert_eq!(FilterMatch::default(), FilterMatch::All);
    assert!(FilterMatch::All.is_all() && !FilterMatch::Any.is_all());
    assert_eq!(FilterMatch::parse("ALL"), Some(FilterMatch::All));
    assert_eq!(FilterMatch::parse(" any "), Some(FilterMatch::Any));
    assert_eq!(FilterMatch::parse("none"), None);
    assert_eq!(
        serde_json::to_value(FilterMatch::Any).unwrap(),
        json!("any")
    );
}
