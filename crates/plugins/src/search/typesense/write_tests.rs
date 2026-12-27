use super::TypesenseEngine;
use super::write::{ImportResult, import_results, settle_imports};
use crate::search::{IndexOperation, IndexWriter, OperationOutcome, SearchError};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    body: String,
}

#[derive(Default)]
struct MockState {
    docs: HashMap<String, Value>,
    requests: Vec<RecordedRequest>,
}

struct MockTypesense {
    url: String,
    state: Arc<Mutex<MockState>>,
    task: JoinHandle<()>,
}

impl Drop for MockTypesense {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl MockTypesense {
    async fn start(initial_docs: Vec<(&str, Value)>) -> Self {
        let state = Arc::new(Mutex::new(MockState {
            docs: initial_docs
                .into_iter()
                .map(|(id, doc)| (id.to_owned(), doc))
                .collect(),
            requests: Vec::new(),
        }));
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let shared = state.clone();
        let task = tokio::spawn(async move {
            while let Ok((mut stream, _)) = listener.accept().await {
                let mut head = Vec::new();
                let mut byte = [0u8; 1];
                while !head.ends_with(b"\r\n\r\n") {
                    if stream.read_exact(&mut byte).await.is_err() {
                        break;
                    }
                    head.push(byte[0]);
                }
                let head_str = String::from_utf8_lossy(&head);
                let Some(request_line) = head_str.lines().next() else {
                    continue;
                };
                let mut parts = request_line.split_whitespace();
                let method = parts.next().unwrap_or_default().to_owned();
                let target = parts.next().unwrap_or_default().to_owned();
                let content_len = head_str
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("content-length")
                            .then(|| value.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                let mut body_bytes = vec![0u8; content_len];
                if content_len > 0 && stream.read_exact(&mut body_bytes).await.is_err() {
                    continue;
                }
                let body = String::from_utf8(body_bytes).unwrap();
                let reply_body = handle_request(&shared, &method, &target, &body);
                let response = format!(
                    "HTTP/1.1 200 OK\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                    reply_body.len(),
                    reply_body
                );
                let _ = stream.write_all(response.as_bytes()).await;
            }
        });
        Self { url, state, task }
    }

    fn engine(&self) -> TypesenseEngine {
        TypesenseEngine::new(&self.url, "test-key", Duration::from_secs(5)).unwrap()
    }

    fn docs(&self) -> HashMap<String, Value> {
        self.state.lock().unwrap().docs.clone()
    }

    fn requests(&self) -> Vec<RecordedRequest> {
        self.state.lock().unwrap().requests.clone()
    }
}

fn handle_request(state: &Arc<Mutex<MockState>>, method: &str, target: &str, body: &str) -> String {
    let mut guard = state.lock().unwrap();
    guard.requests.push(RecordedRequest {
        method: method.to_owned(),
        target: target.to_owned(),
        body: body.to_owned(),
    });
    if method == "POST" && target.contains("/documents/import") {
        let mut lines = Vec::new();
        for line in body.lines().filter(|line| !line.trim().is_empty()) {
            let doc: Value = serde_json::from_str(line).unwrap();
            let id = doc.get("id").and_then(Value::as_str).unwrap().to_owned();
            guard.docs.insert(id, doc);
            lines.push(r#"{"success":true}"#);
        }
        return lines.join("\n");
    }
    if method == "DELETE" && target.contains("/documents") {
        let query = target.split_once('?').map_or("", |(_, q)| q);
        let filter_raw = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("filter_by="))
            .unwrap_or_default();
        let decoded = percent_encoding::percent_decode_str(&filter_raw.replace('+', " "))
            .decode_utf8_lossy()
            .into_owned();
        let inner = decoded
            .strip_prefix("id:=[")
            .and_then(|rest| rest.strip_suffix(']'))
            .unwrap_or_default();
        let mut deleted = 0usize;
        for item in inner.split(',').filter(|s| !s.is_empty()) {
            let id = item.trim_matches('`');
            if guard.docs.remove(id).is_some() {
                deleted += 1;
            }
        }
        return format!(r#"{{"num_deleted":{deleted}}}"#);
    }
    "{}".to_owned()
}

#[test]
fn import_results_must_cover_every_submitted_document() {
    let mut outcomes = vec![OperationOutcome::Applied; 3];
    let short = import_results(r#"{"success":true}"#).unwrap();
    assert!(matches!(
        settle_imports(&mut outcomes, &[0, 2], &short),
        Err(SearchError::Engine(_))
    ));
    let full: Vec<ImportResult> =
        import_results("{\"success\":true}\n{\"success\":false}").unwrap();
    settle_imports(&mut outcomes, &[0, 2], &full).unwrap();
    assert_eq!(outcomes[0], OperationOutcome::Applied);
    assert!(matches!(outcomes[2], OperationOutcome::Failed(_)));
}

#[tokio::test]
async fn same_key_delete_then_upsert_keeps_new_document() {
    let mock = MockTypesense::start(vec![("doc-1", json!({"id": "doc-1", "title": "old"}))]).await;
    let engine = mock.engine();
    let ops = vec![
        IndexOperation::Delete {
            key: "doc-1".to_owned(),
            version: 1,
        },
        IndexOperation::Upsert {
            key: "doc-1".to_owned(),
            version: 2,
            document: json!({"title": "new"}),
        },
    ];
    let outcomes = engine.upsert_batch("docs", ops).await.unwrap();
    assert_eq!(
        outcomes,
        vec![OperationOutcome::Applied, OperationOutcome::Applied]
    );
    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "DELETE");
    assert_eq!(requests[1].method, "POST");
    assert_eq!(
        mock.docs().get("doc-1"),
        Some(&json!({"id": "doc-1", "title": "new"}))
    );
}

#[tokio::test]
async fn same_key_upsert_then_delete_removes_document() {
    let mock = MockTypesense::start(vec![]).await;
    let engine = mock.engine();
    let ops = vec![
        IndexOperation::Upsert {
            key: "doc-1".to_owned(),
            version: 1,
            document: json!({"title": "v1"}),
        },
        IndexOperation::Delete {
            key: "doc-1".to_owned(),
            version: 2,
        },
    ];
    let outcomes = engine.upsert_batch("docs", ops).await.unwrap();
    assert_eq!(
        outcomes,
        vec![OperationOutcome::Applied, OperationOutcome::Applied]
    );
    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[1].method, "DELETE");
    assert!(!mock.docs().contains_key("doc-1"));
}

#[tokio::test]
async fn pure_upsert_batch_sends_single_jsonl_request() {
    let mock = MockTypesense::start(vec![]).await;
    let engine = mock.engine();
    let ops = vec![
        IndexOperation::Upsert {
            key: "1".to_owned(),
            version: 1,
            document: json!({"title": "a"}),
        },
        IndexOperation::Upsert {
            key: "2".to_owned(),
            version: 2,
            document: json!({"title": "b"}),
        },
        IndexOperation::Upsert {
            key: "3".to_owned(),
            version: 3,
            document: json!({"title": "c"}),
        },
    ];
    let outcomes = engine.upsert_batch("docs", ops).await.unwrap();
    assert_eq!(outcomes, vec![OperationOutcome::Applied; 3]);
    let requests = mock.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "POST");
    assert!(requests[0].target.contains("/documents/import"));
    let lines: Vec<&str> = requests[0].body.lines().collect();
    assert_eq!(lines.len(), 3);
    assert_eq!(mock.docs().len(), 3);
    assert_eq!(
        mock.docs().get("2"),
        Some(&json!({"id": "2", "title": "b"}))
    );
}

#[tokio::test]
async fn interleaved_runs_and_invalid_document_preserve_order() {
    let mock = MockTypesense::start(vec![("c", json!({"id": "c", "v": 0}))]).await;
    let engine = mock.engine();
    let ops = vec![
        IndexOperation::Upsert {
            key: "a".to_owned(),
            version: 1,
            document: json!({"v": 1}),
        },
        IndexOperation::Upsert {
            key: "bad".to_owned(),
            version: 2,
            document: json!("not-an-object"),
        },
        IndexOperation::Upsert {
            key: "b".to_owned(),
            version: 3,
            document: json!({"v": 2}),
        },
        IndexOperation::Delete {
            key: "a".to_owned(),
            version: 4,
        },
        IndexOperation::Delete {
            key: "c".to_owned(),
            version: 5,
        },
        IndexOperation::Upsert {
            key: "a".to_owned(),
            version: 6,
            document: json!({"v": 3}),
        },
    ];
    let outcomes = engine.upsert_batch("docs", ops).await.unwrap();
    assert_eq!(outcomes[0], OperationOutcome::Applied);
    assert!(matches!(outcomes[1], OperationOutcome::Failed(_)));
    assert_eq!(outcomes[2], OperationOutcome::Applied);
    assert_eq!(outcomes[3], OperationOutcome::Applied);
    assert_eq!(outcomes[4], OperationOutcome::Applied);
    assert_eq!(outcomes[5], OperationOutcome::Applied);

    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    assert_eq!(requests[0].method, "POST");
    assert_eq!(requests[0].body.lines().count(), 2);
    assert_eq!(requests[1].method, "DELETE");
    assert_eq!(requests[2].method, "POST");
    assert_eq!(requests[2].body.lines().count(), 1);

    let docs = mock.docs();
    assert_eq!(docs.get("a"), Some(&json!({"id": "a", "v": 3})));
    assert_eq!(docs.get("b"), Some(&json!({"id": "b", "v": 2})));
    assert!(!docs.contains_key("c"));
    assert!(!docs.contains_key("bad"));
}
