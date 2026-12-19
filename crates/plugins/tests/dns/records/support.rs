use axum::Router;
use kxed_plugins::dns::DnsOwner;
use std::net::SocketAddr;

pub async fn serve(app: Router) -> SocketAddr {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let addr = listener.local_addr().expect("addr");
    tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });
    addr
}

pub fn owner(value: &str) -> DnsOwner {
    DnsOwner::new(value).expect("owner")
}
