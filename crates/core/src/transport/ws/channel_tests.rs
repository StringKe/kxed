use super::*;
use futures_util::future::BoxFuture;
use parking_lot::Mutex;

/// 记录 join 的 topic；`capacity` 之后的 join 返回 `Busy`，与 host 的每连接 topic 上限同一形态。
#[derive(Default)]
struct JoinSink {
    request: Option<RequestContext>,
    joined: Mutex<Vec<String>>,
    capacity: usize,
}

impl ConnectionSink for JoinSink {
    fn request_context(&self) -> Option<&RequestContext> {
        self.request.as_ref()
    }

    fn send_bytes(&self, _: Bytes) -> Result<(), Reject> {
        Ok(())
    }

    fn send_text(&self, _: Utf8Bytes) -> Result<(), Reject> {
        Ok(())
    }

    fn send_text_wait(&self, _: Utf8Bytes) -> BoxFuture<'_, Result<(), Reject>> {
        Box::pin(async { Ok(()) })
    }

    fn bind(&self, _: Uid) -> Result<(), Reject> {
        Ok(())
    }

    fn unbind(&self) -> Result<(), Reject> {
        Ok(())
    }

    fn join(&self, topic: &str) -> Result<(), Reject> {
        let mut joined = self.joined.lock();
        if joined.len() >= self.capacity {
            return Err(Reject::Busy);
        }
        joined.push(topic.to_owned());
        Ok(())
    }

    fn leave(&self, _: &str) -> Result<(), Reject> {
        Ok(())
    }

    fn close(&self) -> Result<(), Reject> {
        Ok(())
    }

    fn terminate(&self) {}

    fn is_terminated(&self) -> bool {
        false
    }
}

/// `public.` 开头放行，`broken` 模拟规则查库失败，`whoami` 要求身份，其余拒绝。
struct Rules;

impl ChannelAuthorizer for Rules {
    fn authorize(&self, ctx: ChannelCtx) -> BoxFuture<'static, Result<(), AppErr>> {
        Box::pin(async move {
            let topic = ctx.topic().to_owned();
            let outcome = match topic.as_str() {
                "broken" => Err(AppErr::internal("database is down")),
                "whoami" => ctx.as_ref().require_identity().await.map(|_| true),
                "lookup" => Err(AppErr::new(StatusCode::NOT_FOUND, "no such order")),
                other => Ok(other.starts_with("public.")),
            };
            rule_outcome(&topic, outcome)
        })
    }
}

fn socket(gate: bool, capacity: usize) -> (Ws, Arc<JoinSink>) {
    let state = AppState::default();
    if gate {
        state
            .insert("test", SharedChannelAuthorizer::new(Arc::new(Rules)))
            .unwrap();
    }
    let sink = Arc::new(JoinSink {
        request: Some(RequestContext::new("upgrade", state)),
        capacity,
        ..JoinSink::default()
    });
    let stream = futures_util::stream::iter(Vec::<Result<Message, axum::Error>>::new());
    let (ws, _pump) = Ws::with_read_pump(stream, sink.clone(), watch::channel(false).1, None);
    (ws, sink)
}

fn code(error: &AppErr) -> (u16, Option<&str>) {
    (error.status().as_u16(), error.code())
}

#[tokio::test]
async fn only_an_allowed_subscription_joins_the_topic() {
    let (ws, sink) = socket(true, 8);
    ws.subscribe("public.news").await.unwrap();
    let denied = ws.subscribe("orders.42").await.unwrap_err();
    assert_eq!(code(&denied), (403, Some("channel_denied")));
    let broken = ws.subscribe("broken").await.unwrap_err();
    assert_eq!(code(&broken), (503, Some("channel_unavailable")));
    assert!(!broken.to_string().contains("database"), "{broken}");
    let lookup = ws.subscribe("lookup").await.unwrap_err();
    assert_eq!(code(&lookup), (403, Some("channel_denied")));
    let anonymous = ws.subscribe("whoami").await.unwrap_err();
    assert_eq!(anonymous.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(*sink.joined.lock(), vec!["public.news".to_owned()]);
}

#[tokio::test]
async fn without_channel_rules_every_subscription_is_denied() {
    let (ws, sink) = socket(false, 8);
    let denied = ws.subscribe("public.news").await.unwrap_err();
    assert_eq!(code(&denied), (403, Some("channel_denied")));
    assert!(sink.joined.lock().is_empty());
}

#[tokio::test]
async fn the_per_connection_topic_limit_is_a_429() {
    let (ws, sink) = socket(true, 1);
    ws.subscribe("public.a").await.unwrap();
    let limited = ws.subscribe("public.b").await.unwrap_err();
    assert_eq!(code(&limited), (429, Some("topic_limit_exceeded")));
    assert_eq!(sink.joined.lock().len(), 1);
}

#[test]
fn channel_params_parse_typed_values() {
    let params = ChannelParams::new([("id".to_owned(), "42".to_owned())]);
    assert_eq!(params.get::<i64>("id").unwrap(), 42);
    assert_eq!(params.raw("id"), Some("42"));
    assert_eq!(
        params.get::<i64>("tenant").unwrap_err().status(),
        StatusCode::BAD_REQUEST
    );
    let malformed = ChannelParams::new([("id".to_owned(), "x".to_owned())]);
    assert_eq!(
        malformed.get::<i64>("id").unwrap_err().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        rule_outcome("orders.x", malformed.get::<i64>("id").map(|_| true))
            .unwrap_err()
            .code(),
        Some("channel_denied")
    );
}

#[test]
fn a_socket_without_a_registered_id_reports_none() {
    let (ws, _) = socket(true, 1);
    assert_eq!(ws.connection_id(), None);
    let ws = ws.with_connection_id(ConnectionId::new(7));
    assert_eq!(ws.connection_id().map(ConnectionId::get), Some(7));
}
