use super::*;
use kxed_core::http::header::RETRY_AFTER;

const SECRET: &str = "postgres://user:hunter2@db.internal:5432";

type Build = fn() -> LiveError;

const PRIVATE: [Build; 2] = [
    || LiveError::internal(SECRET),
    || LiveError::unavailable(SECRET),
];

const KIND_MATRIX: [(Build, StatusCode, bool); 7] = [
    (
        || LiveError::invalid("标题不能为空").on_field("title"),
        StatusCode::UNPROCESSABLE_ENTITY,
        false,
    ),
    (
        || LiveError::forbidden("无权查看"),
        StatusCode::FORBIDDEN,
        false,
    ),
    (
        || LiveError::not_found("记录不存在"),
        StatusCode::NOT_FOUND,
        false,
    ),
    (
        || LiveError::conflict("记录已被修改"),
        StatusCode::CONFLICT,
        false,
    ),
    (
        || LiveError::unconfirmed("结果未确认"),
        StatusCode::CONFLICT,
        false,
    ),
    (
        || LiveError::unavailable(SECRET),
        StatusCode::SERVICE_UNAVAILABLE,
        true,
    ),
    (
        || LiveError::internal(SECRET),
        StatusCode::INTERNAL_SERVER_ERROR,
        false,
    ),
];

async fn body_of(response: kxed_core::http::response::Response) -> serde_json::Value {
    let bytes = kxed_core::http::body::to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("error body");
    serde_json::from_slice(&bytes).expect("error JSON")
}

#[tokio::test]
async fn component_errors_map_status_retry_after_code_and_message_by_kind() {
    for (build, status, retry) in KIND_MATRIX {
        let error = build();
        let responses = [
            mount_error_response(MountError::Component(build())),
            runtime_error_response(RuntimeError::Component(build())),
            runtime_error_response(RuntimeError::Navigation(MountError::Component(build()))),
        ];
        for response in responses {
            assert_eq!(response.status(), status, "{}", error.code());
            assert_eq!(
                response.headers().contains_key(RETRY_AFTER),
                retry,
                "{}",
                error.code()
            );
            let body = body_of(response).await;
            assert_eq!(body["error"], error.code());
            assert_eq!(body["message"], error.message());
            let fields = serde_json::json!(error.fields());
            assert_eq!(
                body.get("fields").unwrap_or(&serde_json::json!({})),
                &fields
            );
            assert!(!body.to_string().contains("hunter2"), "{body}");
        }
    }
}

/// 两个出口（HTTP 响应与 WebSocket 侧的 `AppErr`）必须给出同一段固定文案。
/// 只要有一条把业务原文交出去，脱敏就等于没做。
#[test]
fn every_public_exit_redacts_the_private_component_detail() {
    for build in PRIVATE {
        let fixed = build().message().to_string();
        let runtime = [
            RuntimeError::Component(build()),
            RuntimeError::Upload(build()),
            RuntimeError::Navigation(MountError::Component(build())),
        ];
        for runtime in runtime {
            let public = public_runtime_message(&runtime);
            let app = runtime_app_error(runtime).to_string();
            assert_eq!(public, fixed);
            assert_eq!(app, fixed);
            assert!(!app.contains("hunter2"), "{app}");
        }
        assert_eq!(public_mount_message(&MountError::Component(build())), fixed);
    }
    let serialization = runtime_app_error(RuntimeError::Serialization(SECRET.into())).to_string();
    assert!(!serialization.contains("hunter2"), "{serialization}");
}

#[test]
fn public_component_messages_reach_every_exit_unchanged() {
    let build = || LiveError::not_found("记录不存在").with_source(SECRET);
    let app = runtime_app_error(RuntimeError::Component(build()));
    assert_eq!(app.status(), StatusCode::NOT_FOUND);
    assert_eq!(app.to_string(), "记录不存在");
    assert_eq!(
        public_mount_message(&MountError::Component(build())),
        "记录不存在"
    );
}

#[test]
fn every_transient_unavailable_carries_retry_after() {
    let runtime = [
        RuntimeError::Busy { resource: "queue" },
        RuntimeError::Addressing,
        RuntimeError::Navigation(MountError::Capacity),
        RuntimeError::Navigation(MountError::Draining),
        RuntimeError::Navigation(MountError::Addressing),
        RuntimeError::Navigation(MountError::Timeout),
        RuntimeError::Navigation(MountError::Component(LiveError::unavailable(SECRET))),
    ];
    for error in runtime {
        let label = format!("{error:?}");
        let response = runtime_error_response(error);
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{label}"
        );
        assert!(response.headers().contains_key(RETRY_AFTER), "{label}");
    }
    for error in [
        MountError::Capacity,
        MountError::Draining,
        MountError::Addressing,
        MountError::Timeout,
        MountError::Component(LiveError::unavailable(SECRET)),
    ] {
        let label = format!("{error:?}");
        let response = mount_error_response(error);
        assert_eq!(
            response.status(),
            StatusCode::SERVICE_UNAVAILABLE,
            "{label}"
        );
        assert!(response.headers().contains_key(RETRY_AFTER), "{label}");
    }
    let missing_handler = runtime_error_response(RuntimeError::UploadUnavailable);
    assert_eq!(missing_handler.status(), StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!missing_handler.headers().contains_key(RETRY_AFTER));
}

#[test]
fn an_interrupted_command_asks_for_a_resync_instead_of_a_resend() {
    for error in [RuntimeError::Interrupted, RuntimeError::OutcomeUnknown] {
        let label = format!("{error:?}");
        let response = runtime_error_response(error);
        assert_eq!(response.status(), StatusCode::CONFLICT, "{label}");
        assert!(!response.headers().contains_key(RETRY_AFTER), "{label}");
    }
}

#[test]
fn redaction_warnings_are_merged_into_one_per_window() {
    let window = kxed_livecell::WarnWindow::default();
    let (warnings, guard) = crate::livecell::warn_count::WarnCount::install();
    for _ in 0..50 {
        assert_eq!(
            redact_in(&window, "livecell component failed", &SECRET),
            "livecell component failed"
        );
        public_live_message_in(&window, &LiveError::unavailable(SECRET));
    }
    drop(guard);
    assert_eq!(warnings.count(), 1);
}

#[test]
fn user_facing_component_errors_do_not_warn() {
    let window = kxed_livecell::WarnWindow::default();
    let (warnings, guard) = crate::livecell::warn_count::WarnCount::install();
    for error in [
        LiveError::invalid("标题不能为空"),
        LiveError::forbidden("无权查看"),
        LiveError::not_found("记录不存在"),
        LiveError::conflict("记录已被修改"),
    ] {
        public_live_message_in(&window, &error);
    }
    drop(guard);
    assert_eq!(warnings.count(), 0);
}

#[tokio::test]
async fn first_screen_error_page_writes_lang_and_text_direction() {
    let runtime = kxed_livecell::LivecellRuntime::default();
    let catalog = kxed_livecell::Catalog::builder()
        .add_ftl("en", "hello = Hello")
        .and_then(|builder| builder.add_ftl("ar", "hello = مرحبا"))
        .expect("catalog")
        .build();
    let ar = kxed_livecell::Locale::parse("ar").expect("ar");
    runtime
        .i18n(
            catalog,
            kxed_livecell::Locale::en(),
            vec![kxed_livecell::Locale::en(), ar],
        )
        .expect("install i18n");
    let viewer = kxed_livecell::Viewer::anonymous();
    let exits = Exits::default();

    let mut rtl_headers = kxed_core::http::HeaderMap::new();
    rtl_headers.insert(
        kxed_core::http::header::ACCEPT,
        "text/html".parse().unwrap(),
    );
    rtl_headers.insert(
        kxed_core::http::header::ACCEPT_LANGUAGE,
        "ar".parse().unwrap(),
    );
    let rtl_screen = FirstScreen {
        runtime: &runtime,
        headers: &rtl_headers,
        viewer: &viewer,
        exits: &exits,
        layout: None,
        retry_href: "/",
    };
    let rtl_response =
        rtl_screen.mount_failure(MountError::Component(LiveError::not_found("missing")));
    let rtl_bytes = kxed_core::http::body::to_bytes(rtl_response.into_body(), usize::MAX)
        .await
        .expect("rtl body");
    let rtl_html = String::from_utf8(rtl_bytes.to_vec()).expect("utf8");
    assert!(
        rtl_html.contains("<html dir=\"rtl\" lang=\"ar\">")
            || rtl_html.contains("<html lang=\"ar\" dir=\"rtl\">"),
        "{rtl_html}"
    );

    let mut ltr_headers = kxed_core::http::HeaderMap::new();
    ltr_headers.insert(
        kxed_core::http::header::ACCEPT,
        "text/html".parse().unwrap(),
    );
    ltr_headers.insert(
        kxed_core::http::header::ACCEPT_LANGUAGE,
        "en".parse().unwrap(),
    );
    let ltr_layout = kxed_livecell::Layout::new()
        .with_favicon("/favicon.svg")
        .with_title_suffix("Acme Console");
    let ltr_screen = FirstScreen {
        runtime: &runtime,
        headers: &ltr_headers,
        viewer: &viewer,
        exits: &exits,
        layout: Some(&ltr_layout),
        retry_href: "/",
    };
    let ltr_response =
        ltr_screen.mount_failure(MountError::Component(LiveError::not_found("missing")));
    let ltr_bytes = kxed_core::http::body::to_bytes(ltr_response.into_body(), usize::MAX)
        .await
        .expect("ltr body");
    let ltr_html = String::from_utf8(ltr_bytes.to_vec()).expect("utf8");
    assert!(
        ltr_html.contains("<html dir=\"ltr\" lang=\"en\">")
            || ltr_html.contains("<html lang=\"en\" dir=\"ltr\">"),
        "{ltr_html}"
    );
    assert!(ltr_html.contains("/favicon.svg"), "{ltr_html}");
    assert!(ltr_html.contains("Refresh page"), "{ltr_html}");

    let busy_response = ltr_screen.status_failure(
        StatusCode::TOO_MANY_REQUESTS,
        kxed_core::http::response::IntoResponse::into_response(StatusCode::TOO_MANY_REQUESTS),
    );
    let busy_bytes = kxed_core::http::body::to_bytes(busy_response.into_body(), usize::MAX)
        .await
        .expect("busy body");
    let busy_html = String::from_utf8(busy_bytes.to_vec()).expect("utf8");
    assert!(busy_html.contains("429"), "{busy_html}");
    assert!(busy_html.contains("Too many requests"), "{busy_html}");
    assert!(busy_html.contains("Refresh page"), "{busy_html}");
}

#[tokio::test]
async fn session_page_limit_returns_429_with_retry_after_while_payload_limits_stay_413() {
    let limit = |resource| MountError::ResourceLimit {
        resource,
        limit: 32,
    };
    for response in [
        mount_error_response(limit(SESSION_PAGE_LIMIT_RESOURCE)),
        runtime_error_response(RuntimeError::ResourceLimit {
            resource: SESSION_PAGE_LIMIT_RESOURCE,
            limit: 32,
        }),
        runtime_error_response(RuntimeError::Navigation(limit(SESSION_PAGE_LIMIT_RESOURCE))),
    ] {
        assert_eq!(response.status(), StatusCode::TOO_MANY_REQUESTS);
        assert!(response.headers().contains_key(RETRY_AFTER));
    }
    for response in [
        mount_error_response(limit("html bytes")),
        runtime_error_response(RuntimeError::ResourceLimit {
            resource: "upload_bytes",
            limit: 256,
        }),
    ] {
        assert_eq!(response.status(), StatusCode::PAYLOAD_TOO_LARGE);
        assert!(!response.headers().contains_key(RETRY_AFTER));
    }

    let runtime = kxed_livecell::LivecellRuntime::default();
    let en = kxed_livecell::Locale::en();
    let zh = kxed_livecell::Locale::parse("zh-CN").unwrap();
    let catalog = kxed_livecell::Catalog::builder()
        .add_ftl("en", "k = e")
        .and_then(|b| b.add_ftl("zh-CN", "k = z"))
        .unwrap()
        .build();
    runtime.i18n(catalog, en.clone(), vec![en, zh]).unwrap();
    let (viewer, exits) = (kxed_livecell::Viewer::anonymous(), Exits::default());
    let headers = kxed_core::http::HeaderMap::from_iter([
        (
            kxed_core::http::header::ACCEPT,
            "text/html".parse().unwrap(),
        ),
        (
            kxed_core::http::header::ACCEPT_LANGUAGE,
            "zh-CN".parse().unwrap(),
        ),
    ]);
    let screen = FirstScreen {
        runtime: &runtime,
        headers: &headers,
        viewer: &viewer,
        exits: &exits,
        layout: None,
        retry_href: "/admin",
    };
    let page = screen.mount_failure(limit(SESSION_PAGE_LIMIT_RESOURCE));
    assert_eq!(page.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(page.headers().contains_key(RETRY_AFTER));
    let raw = kxed_core::http::body::to_bytes(page.into_body(), usize::MAX)
        .await
        .unwrap();
    let html = String::from_utf8(raw.to_vec()).unwrap();
    assert!(
        html.contains("429") && html.contains("请求过于频繁") && !html.contains("页面无法打开"),
        "{html}"
    );
    let forwarded = screen.forwarded_failure(429, bytes::Bytes::from_static(b"{}"), None);
    assert_eq!(forwarded.status(), StatusCode::TOO_MANY_REQUESTS);
    assert!(forwarded.headers().contains_key(RETRY_AFTER));
}
