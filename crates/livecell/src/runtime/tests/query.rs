use super::support::{message, Counter};
use super::*;
use crate::{Catalog, ComponentUpdate, Locale, QueryCtx};
use serde_json::json;
use std::sync::atomic::AtomicBool;

struct Greeting;

impl LiveComponent for Greeting {
    async fn event(
        &mut self,
        _event: ComponentEvent,
        _ctx: &mut EventCtx<'_>,
    ) -> crate::LiveResult {
        Ok(())
    }

    async fn query(&self, _event: ComponentEvent, ctx: &mut QueryCtx<'_>) -> crate::LiveResult {
        let text = crate::i18n::app_text(&ctx, "greeting", &[]);
        ctx.return_value(json!([ctx.locale().to_string(), text]));
        Ok(())
    }

    fn render(&self, _ctx: RenderCtx<'_>) -> impl crate::RenderSsr {
        crate::PreEscaped("<div></div>")
    }
}

/// 只读 query 与事件一样带着 page 协商出的语言与应用目录。
#[tokio::test]
async fn query_reads_the_page_language_and_the_application_catalog() {
    let runtime = LivecellRuntime::default();
    let zh = Locale::parse("zh-CN").unwrap();
    let catalog = Catalog::builder()
        .add_ftl("en", "greeting = Hello")
        .unwrap()
        .add_ftl("zh-CN", "greeting = 你好")
        .unwrap()
        .build();
    runtime
        .i18n(catalog, Locale::en(), vec![Locale::en(), zh.clone()])
        .unwrap();
    runtime.page("/greeting", || Greeting).unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount_localized("/greeting", None, viewer.clone(), None, zh)
        .await
        .unwrap();
    let mut query = message(&mounted);
    query.kind = ClientKind::Query;
    query.target = "greeting".to_string();
    query.calls[0].method = "greeting".to_string();
    let response = runtime.handle(query, &viewer).await.unwrap();
    assert_eq!(response.returns, vec![json!(["zh-CN", "你好"])]);
}

#[tokio::test]
async fn query_is_read_only_and_keeps_the_revision() {
    let runtime = LivecellRuntime::default();
    runtime
        .page("/counter", || Counter {
            value: 7,
            dropped: Arc::new(AtomicBool::new(false)),
        })
        .unwrap();
    let viewer = Viewer::authenticated("alice");
    let mounted = runtime
        .mount("/counter", None, viewer.clone())
        .await
        .unwrap();
    let mut query = message(&mounted);
    query.kind = ClientKind::Query;
    query.target = "value".to_string();
    query.calls[0].method = "value".to_string();
    let response = runtime.handle(query.clone(), &viewer).await.unwrap();
    assert_eq!(response.revision, 0);
    assert_eq!(response.returns, vec![json!(7)]);
    assert!(response.effects.is_empty());
    query.event_id = "query-with-update".to_string();
    query.updates.push(ComponentUpdate {
        path: "value".to_string(),
        value: json!(9),
        part: None,
    });
    assert_eq!(
        runtime.handle(query, &viewer).await,
        Err(RuntimeError::InvalidMessage)
    );
}
