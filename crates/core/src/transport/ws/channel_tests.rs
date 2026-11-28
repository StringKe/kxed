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

fn socket(capacity: usize) -> (Ws, Arc<JoinSink>) {
    let state = AppState::default();
    let sink = Arc::new(JoinSink {
        request: Some(RequestContext::new("upgrade", state)),
        capacity,
        ..JoinSink::default()
    });
    let stream = futures_util::stream::iter(Vec::<Result<Message, axum::Error>>::new());
    let (ws, _pump) = Ws::with_read_pump(stream, sink.clone(), watch::channel(false).1, None);
    (ws, sink)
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
}

#[test]
fn a_socket_without_a_registered_id_reports_none() {
    let (ws, _) = socket(1);
    assert_eq!(ws.connection_id(), None);
    let ws = ws.with_connection_id(ConnectionId::new(7));
    assert_eq!(ws.connection_id().map(ConnectionId::get), Some(7));
}
