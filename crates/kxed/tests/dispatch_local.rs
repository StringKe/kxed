use kxed::prelude::*;

#[dispatch]
async fn add_one(x: u32) -> std::result::Result<u32, AppErr> {
    Ok(x + 1)
}

#[tokio::test]
async fn dispatch_local_ask() {
    let runtime = kxed::RuntimeConfig::ephemeral().expect("runtime config");
    let running = App::new()
        .runtime_config(runtime)
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .start()
        .await
        .expect("start");
    let v = add_one(3).await.expect("dispatch");
    assert_eq!(v, 4);
    running.shutdown().await.expect("shutdown");
}
