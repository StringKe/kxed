mod classification;
mod config;
mod deadline;
mod fake;
mod in_flight;
mod lifecycle;
mod propagation;
mod redirect;
mod retry;
mod targets;

use axum::http::StatusCode;
use axum::Router;
use kxed_plugin_http_client::{HttpClient, HttpClientSettings};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;

/// 本机上游：每次请求先计数，第 n 次（从 1 起）回 `reply(n)`。
pub struct Upstream {
    pub base: String,
    hits: Arc<AtomicUsize>,
}

impl Upstream {
    pub async fn start<F>(reply: F) -> Self
    where
        F: Fn(usize) -> (StatusCode, String) + Clone + Send + Sync + 'static,
    {
        let hits = Arc::new(AtomicUsize::new(0));
        let counter = hits.clone();
        let router = Router::new().fallback(move || {
            let hit = counter.fetch_add(1, Ordering::SeqCst) + 1;
            let reply = reply.clone();
            async move { reply(hit) }
        });
        Self {
            base: serve(router).await,
            hits,
        }
    }

    /// 每次都回同一个状态与正文。
    pub async fn answering(status: StatusCode, body: &str) -> Self {
        let body = body.to_owned();
        Self::start(move |_| (status, body.clone())).await
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    pub fn hits(&self) -> usize {
        self.hits.load(Ordering::SeqCst)
    }
}

pub async fn serve(router: Router) -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    format!("http://{address}")
}

/// 刚释放的本机端口，连接会被拒绝。
pub async fn refused_url() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    drop(listener);
    format!("http://{address}/")
}

pub fn client(timeout: Duration) -> HttpClient {
    HttpClient::new(&HttpClientSettings {
        timeout,
        connect_timeout: timeout,
        ..HttpClientSettings::default()
    })
    .unwrap()
}
