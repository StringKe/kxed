use super::support::message;
use super::*;
use crate::{ComponentFuture, ComponentUpdate, Html, LiveError, LiveErrorKind, QueryContext};
use serde_json::json;

const SECRET: &str = "postgres://app:hunter2@db.internal:5432/app refused";

fn error_of(kind: LiveErrorKind) -> LiveError {
    match kind {
        LiveErrorKind::Invalid => LiveError::invalid("标题不能为空"),
        LiveErrorKind::Forbidden => LiveError::forbidden("无权查看"),
        LiveErrorKind::NotFound => LiveError::not_found("记录不存在"),
        LiveErrorKind::Conflict => LiveError::conflict("记录已被修改"),
        LiveErrorKind::Unconfirmed => LiveError::unconfirmed("结果未确认"),
        LiveErrorKind::Unavailable => LiveError::unavailable(SECRET),
        _ => LiveError::internal(SECRET),
    }
}

const KINDS: [LiveErrorKind; 7] = [
    LiveErrorKind::Invalid,
    LiveErrorKind::Forbidden,
    LiveErrorKind::NotFound,
    LiveErrorKind::Conflict,
    LiveErrorKind::Unconfirmed,
    LiveErrorKind::Unavailable,
    LiveErrorKind::Internal,
];

struct Form {
    mount: Option<LiveErrorKind>,
    query_denied: bool,
}

impl LiveComponent for Form {
    fn mount<'a>(&'a mut self, _context: &'a mut MountContext<'_>) -> ComponentFuture<'a> {
        let failure = self.mount.map(error_of);
        Box::pin(async move { failure.map_or(Ok(()), Err) })
    }

    fn event<'a>(
        &'a mut self,
        event: ComponentEvent,
        _context: &'a mut EventContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async move {
            match event.target.as_str() {
                "save" | "field:title" => Err(LiveError::invalid("标题不能为空")
                    .on_field("title")
                    .with_source(SECRET)),
                "publish" => Err(LiveError::conflict("记录已被修改")),
                _ => Err(LiveError::internal(SECRET)),
            }
        })
    }

    fn authorize_query<'a>(&'a mut self, _viewer: &'a Viewer) -> ComponentFuture<'a> {
        let denied = self.query_denied;
        Box::pin(async move {
            match denied {
                true => Err(LiveError::forbidden("无权查询")),
                false => Ok(()),
            }
        })
    }

    fn query<'a>(
        &'a self,
        _event: ComponentEvent,
        _context: &'a mut QueryContext<'_>,
    ) -> ComponentFuture<'a> {
        Box::pin(async { Err(LiveError::unavailable(SECRET)) })
    }

    fn render(&self, context: RenderContext<'_>) -> Html {
        Html::text(context.validation_error("title").unwrap_or("form"))
    }
}

fn form_runtime(query_denied: bool) -> LivecellRuntime {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/form", move || Form {
            mount: None,
            query_denied,
        })
        .unwrap();
    runtime
}

#[tokio::test]
async fn a_mount_failure_keeps_its_kind_and_message() {
    for kind in KINDS {
        let runtime = LivecellRuntime::default();
        runtime
            .page("/form", move || Form {
                mount: Some(kind),
                query_denied: false,
            })
            .unwrap();
        let mounted = runtime.mount("/form", None, Viewer::anonymous()).await;
        let Err(MountError::Component(error)) = mounted else {
            panic!("{kind:?} mount must fail as a component error");
        };
        assert_eq!(error, error_of(kind));
        assert_eq!(runtime.stats().pages, 0);
    }
}

#[tokio::test]
async fn an_invalid_event_with_a_field_reports_validation_and_the_field() {
    let runtime = form_runtime(false);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let mut save = message(&mounted);
    save.calls[0].method = "save".to_string();
    let response = runtime.handle(save, &viewer).await.unwrap();
    let error = response.error.as_ref().expect("command error");
    assert_eq!(error.code, "component_invalid");
    assert_eq!(error.message, "标题不能为空");
    assert_eq!(error.field.as_deref(), Some("title"));
    assert_eq!(error.detail, None);
    assert!(response.effects.iter().any(|effect| matches!(
        effect,
        Effect::Validation { errors } if errors["title"][0] == "标题不能为空"
    )));
    let wire = serde_json::to_string(&response).unwrap();
    assert!(!wire.contains("hunter2"), "{wire}");
    assert!(wire.contains("\"field\":\"title\""), "{wire}");
}

#[tokio::test]
async fn public_and_private_event_failures_reach_the_wire_by_kind() {
    let runtime = form_runtime(false);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let mut publish = message(&mounted);
    publish.calls[0].method = "publish".to_string();
    let response = runtime.handle(publish, &viewer).await.unwrap();
    let error = response.error.expect("conflict");
    assert_eq!(
        (error.code.as_str(), error.message.as_str()),
        ("component_conflict", "记录已被修改")
    );

    let mut crash = message(&mounted);
    crash.revision = response.revision;
    crash.event_id = "crash".to_string();
    crash.calls[0].method = "crash".to_string();
    let response = runtime.handle(crash, &viewer).await.unwrap();
    let error = response.error.as_ref().expect("internal");
    assert_eq!(error.code, "component_internal");
    assert_eq!(error.message, "livecell component failed");
    assert!(error.detail.as_deref().unwrap().contains("hunter2"));
    assert!(!serde_json::to_string(&response)
        .unwrap()
        .contains("hunter2"));
}

#[tokio::test]
async fn a_rejected_written_field_update_shows_the_field_message() {
    let runtime = form_runtime(false);
    let viewer = Viewer::anonymous();
    let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
    let mut update = message(&mounted);
    update.calls.clear();
    update.updates.push(ComponentUpdate {
        path: "field:title".to_string(),
        value: json!(""),
    });
    let response = runtime.handle(update, &viewer).await.unwrap();
    assert_eq!(response.error, None);
    assert!(response.effects.iter().any(|effect| matches!(
        effect,
        Effect::Validation { errors } if errors["title"][0] == "标题不能为空"
    )));
}

#[tokio::test]
async fn query_authorization_and_query_failures_keep_their_kind() {
    let viewer = Viewer::anonymous();
    for (denied, kind) in [
        (true, LiveErrorKind::Forbidden),
        (false, LiveErrorKind::Unavailable),
    ] {
        let runtime = form_runtime(denied);
        let mounted = runtime.mount("/form", None, viewer.clone()).await.unwrap();
        let mut query = message(&mounted);
        query.kind = ClientKind::Query;
        query.calls[0].method = "value".to_string();
        let Err(RuntimeError::Component(error)) = runtime.handle(query, &viewer).await else {
            panic!("query must fail as a component error");
        };
        assert_eq!(error.kind(), kind);
    }
}
