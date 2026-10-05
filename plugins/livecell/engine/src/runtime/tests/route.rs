use super::*;
use crate::{ComponentFuture, Html};
use std::collections::BTreeMap;

#[derive(Clone, Debug, PartialEq, Eq)]
struct MountSnapshot {
    label: &'static str,
    path: String,
    pattern: String,
    params: BTreeMap<String, String>,
    query: Option<String>,
}

struct ProbePage {
    label: &'static str,
    snapshot: Arc<Mutex<Option<MountSnapshot>>>,
}

impl LiveComponent for ProbePage {
    fn mount<'a>(&'a mut self, context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        *self.snapshot.lock().unwrap() = Some(MountSnapshot {
            label: self.label,
            path: context.path().to_string(),
            pattern: context.route_pattern().to_string(),
            params: context.params().clone(),
            query: context.query().map(str::to_string),
        });
        Box::pin(async { Ok(()) })
    }

    fn event<'a>(
        &'a mut self,
        _event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn render(&self, _context: RenderContext<'_>) -> Html {
        Html::text(self.label)
    }
}

fn register_probe(
    runtime: &LivecellRuntime,
    pattern: &str,
    label: &'static str,
) -> Arc<Mutex<Option<MountSnapshot>>> {
    let snapshot = Arc::new(Mutex::new(None));
    let probe = snapshot.clone();
    runtime
        .page(pattern, move || ProbePage {
            label,
            snapshot: probe.clone(),
        })
        .unwrap();
    snapshot
}

#[tokio::test]
async fn static_route_wins_and_mount_exposes_actual_route_state() {
    let runtime = LivecellRuntime::default();
    let dynamic = register_probe(&runtime, "/users/{id}", "dynamic");
    let exact = register_probe(&runtime, "/users/new", "static");

    let mounted = runtime
        .mount(
            "/users/new",
            Some("tab=details"),
            Viewer::authenticated("alice"),
        )
        .await
        .unwrap();

    assert!(mounted.html.rendered().contains("static"));
    assert!(dynamic.lock().unwrap().is_none());
    assert_eq!(
        exact.lock().unwrap().clone().unwrap(),
        MountSnapshot {
            label: "static",
            path: "/users/new".to_string(),
            pattern: "/users/new".to_string(),
            params: BTreeMap::new(),
            query: Some("tab=details".to_string()),
        }
    );
}

#[tokio::test]
async fn parameters_and_tail_are_decoded_without_changing_the_actual_path() {
    let runtime = LivecellRuntime::default();
    let snapshot = register_probe(&runtime, "/teams/{team}/files/{*tail}", "files");
    runtime
        .mount(
            "/teams/acme%20inc/files/reports/2026%20Q3.csv",
            Some("download=1"),
            Viewer::anonymous(),
        )
        .await
        .unwrap();

    let mounted = snapshot.lock().unwrap().clone().unwrap();
    assert_eq!(
        mounted.path,
        "/teams/acme%20inc/files/reports/2026%20Q3.csv"
    );
    assert_eq!(mounted.pattern, "/teams/{team}/files/{*tail}");
    assert_eq!(mounted.params.get("team").unwrap(), "acme inc");
    assert_eq!(mounted.params.get("tail").unwrap(), "reports/2026 Q3.csv");
    assert_eq!(mounted.query.as_deref(), Some("download=1"));
}

#[tokio::test]
async fn navigation_resolves_the_actual_dynamic_url() {
    let runtime = LivecellRuntime::default();
    register_probe(&runtime, "/start", "start");
    let destination = register_probe(&runtime, "/accounts/{account}/posts/{*slug}", "post");
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime.mount("/start", None, viewer.clone()).await.unwrap();
    let request = ClientMessage {
        version: PROTOCOL_VERSION,
        connection: mounted.connection.clone(),
        page: mounted.page.clone(),
        guard: None,
        csrf: mounted.csrf.clone(),
        revision: mounted.revision,
        event_id: "dynamic-navigation".to_string(),
        kind: ClientKind::Navigate,
        target: "/accounts/alice/posts/hello/world?preview=1".to_string(),
        payload: serde_json::json!({}),
        updates: Vec::new(),
        calls: Vec::new(),
    };

    let response = runtime.handle(request, &viewer).await.unwrap();
    assert_ne!(response.page, mounted.page);
    let destination = destination.lock().unwrap().clone().unwrap();
    assert_eq!(destination.path, "/accounts/alice/posts/hello/world");
    assert_eq!(destination.pattern, "/accounts/{account}/posts/{*slug}");
    assert_eq!(destination.params.get("account").unwrap(), "alice");
    assert_eq!(destination.params.get("slug").unwrap(), "hello/world");
    assert_eq!(destination.query.as_deref(), Some("preview=1"));
}

#[test]
fn registration_rejects_invalid_duplicate_and_ambiguous_patterns() {
    for invalid in [
        "users",
        "//users",
        "/users?tab=one",
        "/users/{}",
        "/users/{*tail}/edit",
        "/users/{bad-name}",
        "/users/{id}/{id}",
        "/users/{id}suffix",
        "/users//{id}",
        "/:id",
        "/*tail",
    ] {
        let runtime = LivecellRuntime::default();
        assert_eq!(
            runtime.page(invalid, || ProbePage {
                label: "invalid",
                snapshot: Arc::new(Mutex::new(None)),
            }),
            Err(MountError::InvalidPath),
            "{invalid}"
        );
    }

    let runtime = LivecellRuntime::default();
    register_probe(&runtime, "/users/{id}", "first");
    assert!(matches!(
        runtime.page("/users/{id}", || ProbePage {
            label: "duplicate",
            snapshot: Arc::new(Mutex::new(None)),
        }),
        Err(MountError::DuplicatePath(path)) if path == "/users/{id}"
    ));
    assert_eq!(
        runtime.page("/users/{name}", || ProbePage {
            label: "ambiguous",
            snapshot: Arc::new(Mutex::new(None)),
        }),
        Err(MountError::AmbiguousPath {
            path: "/users/{name}".to_string(),
            existing: "/users/{id}".to_string(),
        })
    );
    assert_eq!(
        runtime.page("/users/{*tail}", || ProbePage {
            label: "ambiguous-tail",
            snapshot: Arc::new(Mutex::new(None)),
        }),
        Err(MountError::AmbiguousPath {
            path: "/users/{*tail}".to_string(),
            existing: "/users/{id}".to_string(),
        })
    );
}

#[tokio::test]
async fn catch_all_requires_a_non_empty_tail_and_paths_keep_axum_patterns() {
    let runtime = LivecellRuntime::default();
    register_probe(&runtime, "/files/{*tail}", "tail");
    register_probe(&runtime, "/", "root");
    register_probe(&runtime, "/files", "files");
    assert_eq!(runtime.paths(), ["/", "/files", "/files/{*tail}"]);
    assert!(matches!(
        runtime.mount("/files/", None, Viewer::anonymous()).await,
        Err(MountError::NotFound)
    ));
    assert!(matches!(
        runtime.mount("/files/%ZZ", None, Viewer::anonymous()).await,
        Err(MountError::NotFound)
    ));
}

/// 保留字符集与非法 `%` 序列的处理是替换 percent-encoding 实现前后必须逐字节相同的合同。
#[tokio::test]
async fn captures_decode_reserved_octets_and_reject_malformed_percent_sequences() {
    let runtime = LivecellRuntime::default();
    let snapshot = register_probe(&runtime, "/teams/{team}", "team");
    runtime
        .mount("/teams/a%2Fb%3Fc%23d%25e%2Bf", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(
        snapshot.lock().unwrap().clone().unwrap().params["team"],
        "a/b?c#d%e+f"
    );

    runtime
        .mount("/teams/%e4%bd%a0%E5%A5%BD", None, Viewer::anonymous())
        .await
        .unwrap();
    assert_eq!(
        snapshot.lock().unwrap().clone().unwrap().params["team"],
        "你好"
    );

    for path in ["/teams/%", "/teams/%2", "/teams/%2G", "/teams/%ff"] {
        assert!(
            matches!(
                runtime.mount(path, None, Viewer::anonymous()).await,
                Err(MountError::NotFound)
            ),
            "{path}"
        );
    }
}
