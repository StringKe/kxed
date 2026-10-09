use crate::archive::ArchiveGreeting;
use crate::proto::greeter_server::{Greeter, GreeterServer};
use crate::proto::{
    ArchiveReply, ArchiveRequest, CountdownReply, CountdownRequest, HelloReply, HelloRequest,
};
use futures_util::{stream, Stream};
use kxed::grpc::status;
use kxed::prelude::{AppCtx, TaskOptions};
use kxed::{AppCtxTasks as _, AxumRouter};
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use tonic::{Request, Response, Status};

/// 流式回复的条数上限，单个请求不能让服务端生成无界的流。
const COUNTDOWN_MAX: u32 = 100;

/// 本进程应答过的问候数。经 `App::provide` 注入，service 方法按类型从 `AppCtx` 读到同一个实例。
#[derive(Default)]
pub(crate) struct Greeted(AtomicU64);

/// 生成的 server 经 tonic `Routes` 转成 axum router 再挂进公网 graph，请求照常经过框架的准入与 gRPC 消息上限。
pub(crate) fn router() -> AxumRouter {
    tonic::service::Routes::new(GreeterServer::new(GreeterService)).into_axum_router()
}

struct GreeterService;

type Countdown = Pin<Box<dyn Stream<Item = Result<CountdownReply, Status>> + Send>>;

#[tonic::async_trait]
impl Greeter for GreeterService {
    async fn say_hello(
        &self,
        request: Request<HelloRequest>,
    ) -> Result<Response<HelloReply>, Status> {
        // 框架在准入时把请求上下文放进 HTTP 请求扩展，tonic 把扩展原样带进 `tonic::Request`。
        let ctx = AppCtx::from_extensions(request.extensions()).map_err(status)?;
        let name = request.into_inner().name;
        if name.is_empty() {
            return Err(Status::invalid_argument("name is required"));
        }
        let greeted = ctx.require_state::<Greeted>().map_err(status)?;
        let request_id = ctx
            .request_context()
            .map(|scope| scope.request_id().to_owned())
            .unwrap_or_default();
        Ok(Response::new(HelloReply {
            message: format!("Hello, {name}"),
            greeted: greeted.0.fetch_add(1, Ordering::Relaxed) + 1,
            request_id,
        }))
    }

    type CountdownStream = Countdown;

    async fn countdown(
        &self,
        request: Request<CountdownRequest>,
    ) -> Result<Response<Self::CountdownStream>, Status> {
        let from = request.into_inner().from;
        if from > COUNTDOWN_MAX {
            return Err(Status::invalid_argument(format!(
                "from must be at most {COUNTDOWN_MAX}"
            )));
        }
        let replies = stream::iter(
            (1..=from)
                .rev()
                .map(|value| Ok::<_, Status>(CountdownReply { value })),
        );
        Ok(Response::new(Box::pin(replies) as Countdown))
    }

    /// `kxed::grpc::status` 保留 Task 错误的重发语义：存储不可用回 UNAVAILABLE，提交结果未知回 UNKNOWN 并带 `kxed-task-id`。
    async fn archive(
        &self,
        request: Request<ArchiveRequest>,
    ) -> Result<Response<ArchiveReply>, Status> {
        let ctx = AppCtx::from_extensions(request.extensions()).map_err(status)?;
        let name = request.into_inner().name;
        let handle = ctx
            .submit(ArchiveGreeting { name }, TaskOptions::default())
            .await
            .map_err(status)?;
        Ok(Response::new(ArchiveReply {
            task_id: handle.id().to_string(),
        }))
    }
}
