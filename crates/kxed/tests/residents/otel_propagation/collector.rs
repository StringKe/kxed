//! 进程内 OTLP/HTTP JSON 接收端：只记录 `/v1/traces` 与 `/v1/logs` 的请求体。

use serde_json::Value;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

#[derive(Clone, Default)]
pub(super) struct Collector {
    traces: Arc<Mutex<Vec<Value>>>,
    logs: Arc<Mutex<Vec<Value>>>,
}

/// 一条导出记录：发出它的服务名、名字（span 名或日志正文）与 trace id。
#[derive(Debug)]
pub(super) struct Exported {
    pub(super) service: String,
    pub(super) name: String,
    pub(super) trace_id: String,
}

impl Collector {
    pub(super) async fn serve(&self) -> SocketAddr {
        let traces = self.traces.clone();
        let logs = self.logs.clone();
        let router = kxed::http::CoreRouter::new()
            .route(
                "/v1/traces",
                kxed::http::router::post(move |body: kxed::http::Bytes| async move {
                    traces.lock().unwrap().push(parse(&body));
                    "{}"
                }),
            )
            .route(
                "/v1/logs",
                kxed::http::router::post(move |body: kxed::http::Bytes| async move {
                    logs.lock().unwrap().push(parse(&body));
                    "{}"
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("collector bind");
        let addr = listener.local_addr().expect("collector addr");
        tokio::spawn(async move { kxed::http::serve(listener, router).await });
        addr
    }

    pub(super) fn spans(&self) -> Vec<Exported> {
        flatten(
            &self.traces.lock().unwrap(),
            "resourceSpans",
            "scopeSpans",
            "spans",
            |span| span["name"].as_str().map(str::to_owned),
        )
    }

    pub(super) fn logs(&self) -> Vec<Exported> {
        flatten(
            &self.logs.lock().unwrap(),
            "resourceLogs",
            "scopeLogs",
            "logRecords",
            |log| log["body"]["stringValue"].as_str().map(str::to_owned),
        )
    }
}

fn parse(body: &[u8]) -> Value {
    serde_json::from_slice(body).unwrap_or(Value::Null)
}

fn flatten(
    requests: &[Value],
    resources: &str,
    scopes: &str,
    items: &str,
    name: impl Fn(&Value) -> Option<String>,
) -> Vec<Exported> {
    let array = |value: &Value, key: &str| value[key].as_array().cloned().unwrap_or_default();
    let mut exported = Vec::new();
    for request in requests {
        for resource in array(request, resources) {
            let service = array(&resource["resource"], "attributes")
                .into_iter()
                .find(|attribute| attribute["key"] == "service.name")
                .and_then(|attribute| {
                    attribute["value"]["stringValue"]
                        .as_str()
                        .map(str::to_owned)
                })
                .unwrap_or_default();
            for scope in array(&resource, scopes) {
                for item in array(&scope, items) {
                    exported.push(Exported {
                        service: service.clone(),
                        name: name(&item).unwrap_or_default(),
                        trace_id: item["traceId"].as_str().unwrap_or_default().to_lowercase(),
                    });
                }
            }
        }
    }
    exported
}
