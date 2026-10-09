use crate::archive::{ArchiveGreeting, Archived};
use crate::proto::greeter_client::GreeterClient;
use crate::proto::{ArchiveRequest, CountdownRequest, HelloRequest};
use kxed::prelude::*;
use kxed::testing::EVENT_LIMIT;
use kxed::{TaskId, TaskService};
use tonic::transport::{Channel, Endpoint};
use tonic::Code;

async fn start() -> (Running, GreeterClient<Channel>) {
    let mut loader = ConfigLoader::testing()
        .with_override("tasks.storage.url", "sqlite::memory:")
        .unwrap();
    for path in [
        "server.http.bind",
        "fabric.cluster.bind",
        "fabric.gossip.bind",
    ] {
        loader = loader.with_override(path, "127.0.0.1:0").unwrap();
    }
    let running = super::app(loader).unwrap().start().await.unwrap();
    let channel = Endpoint::from_shared(format!("http://{}", running.http_addr()))
        .unwrap()
        .connect()
        .await
        .unwrap();
    (running, GreeterClient::new(channel))
}

fn hello(name: &str) -> HelloRequest {
    HelloRequest {
        name: name.to_owned(),
    }
}

/// 生成的 service 拿到带 request scope 的 `AppCtx`：每次调用有自己的 request id，`provide` 的 state 跨调用共享。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn generated_service_reads_app_state_through_the_request_scoped_ctx() {
    let (running, mut client) = start().await;
    let first = client.say_hello(hello("Ada")).await.unwrap().into_inner();
    let second = client.say_hello(hello("Lin")).await.unwrap().into_inner();
    assert_eq!((first.message.as_str(), first.greeted), ("Hello, Ada", 1));
    assert_eq!((second.message.as_str(), second.greeted), ("Hello, Lin", 2));
    assert!(!first.request_id.is_empty(), "{first:?}");
    assert_ne!(first.request_id, second.request_id);

    let refused = client.say_hello(hello("")).await.unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    let third = client.say_hello(hello("Ada")).await.unwrap().into_inner();
    assert_eq!(
        third.greeted, 3,
        "a refused call does not count as a greeting"
    );
    running.shutdown().await.unwrap();
}

#[kxed::tokio::test(flavor = "multi_thread")]
async fn server_streaming_replies_arrive_in_order_and_the_length_is_bounded() {
    let (running, mut client) = start().await;
    let mut replies = client
        .countdown(CountdownRequest { from: 3 })
        .await
        .unwrap()
        .into_inner();
    let mut values = Vec::new();
    while let Some(reply) = replies.message().await.unwrap() {
        values.push(reply.value);
    }
    assert_eq!(values, [3, 2, 1]);

    let refused = client
        .countdown(CountdownRequest { from: 101 })
        .await
        .unwrap_err();
    assert_eq!(refused.code(), Code::InvalidArgument, "{refused:?}");
    running.shutdown().await.unwrap();
}

/// service 方法提交的 Task 在 worker 上执行；提交失败经 `kxed::grpc::status` 映射，code 与机器码都到达客户端。
#[kxed::tokio::test(flavor = "multi_thread")]
async fn submitted_tasks_run_and_submit_errors_keep_their_code() {
    let (running, mut client) = start().await;
    let archive = |name: &str| ArchiveRequest {
        name: name.to_owned(),
    };
    let reply = client.archive(archive("Ada")).await.unwrap().into_inner();
    let id: TaskId = reply.task_id.parse().unwrap();
    let handle = running
        .app()
        .require_state::<TaskService>()
        .unwrap()
        .lookup::<ArchiveGreeting>(id)
        .await
        .unwrap();
    kxed::tokio::time::timeout(EVENT_LIMIT, handle.result())
        .await
        .expect("the archive task reaches a terminal state")
        .unwrap();
    let archived = running.state::<Archived>().unwrap();
    assert_eq!(archived.names(), ["Ada"]);

    let refused = client.archive(archive(&"x".repeat(200))).await.unwrap_err();
    assert_eq!(refused.code(), Code::ResourceExhausted, "{refused:?}");
    let code = refused.metadata().get("kxed-error").unwrap();
    assert_eq!(code.to_str().unwrap(), "task_too_large");
    assert_eq!(archived.names(), ["Ada"]);
    running.shutdown().await.unwrap();
}
