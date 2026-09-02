//! Resident 多进程 harness 的被测进程：一个普通 `kxed::App`，声明一个 `Counter`
//! Resident，用 HTTP 暴露每次调用的执行进程 pid 与计数。状态经 `KXED_RESIDENT_STORE`
//! 目录里的文件「存储」重建，因此接管后计数必须从存储值延续而不是归零。

use kxed::axum::http::StatusCode;
use kxed::prelude::*;
use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
enum CounterCall {
    Increment,
}

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
struct CounterReply {
    pid: u32,
    value: u64,
    fence: u64,
}

#[derive(Clone, Debug, kxed::serde::Serialize, kxed::serde::Deserialize)]
#[serde(crate = "kxed::serde")]
struct CounterError(String);

struct Counter {
    value: u64,
}

static STORE: OnceLock<PathBuf> = OnceLock::new();

fn store_path(id: &ResidentId) -> PathBuf {
    STORE
        .get()
        .expect("KXED_RESIDENT_STORE is set before the App starts")
        .join(id.as_str())
}

#[kxed::resident(
    namespace = "kxed.bench.counter",
    call = CounterCall,
    reply = CounterReply,
    error = CounterError,
    max_call = 64,
    max_reply = 128,
    idle = "0s",
)]
impl Resident for Counter {
    fn activate(ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, CounterError>> {
        Box::pin(async move {
            let value = match std::fs::read_to_string(store_path(ctx.id())) {
                Ok(text) => text
                    .trim()
                    .parse::<u64>()
                    .map_err(|error| CounterError(error.to_string()))?,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => 0,
                Err(error) => return Err(CounterError(error.to_string())),
            };
            Ok(Counter { value })
        })
    }

    fn handle<'a>(
        &'a mut self,
        call: CounterCall,
        ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<CounterReply, CounterError>> {
        Box::pin(async move {
            let CounterCall::Increment = call;
            self.value += 1;
            std::fs::write(store_path(ctx.id()), self.value.to_string())
                .map_err(|error| CounterError(error.to_string()))?;
            Ok(CounterReply {
                pid: std::process::id(),
                value: self.value,
                fence: ctx.fence(),
            })
        })
    }
}

/// 把每种调用结局映射成稳定的 HTTP 状态：orchestrator 只看状态码与 JSON，
/// 不解析错误文本。
async fn increment(Path(id): Path<String>) -> Result<Json<CounterReply>, AppErr> {
    let id = ResidentId::new(id)
        .map_err(|error| AppErr::new(StatusCode::BAD_REQUEST, error.to_string()))?;
    let counter = kxed::resident::<Counter>(id)
        .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error.to_string()))?;
    match counter.call(CounterCall::Increment).await {
        Ok(reply) => Ok(Json(reply)),
        Err(ResidentCallError::Unavailable) | Err(ResidentCallError::Busy) => {
            Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "unavailable"))
        }
        Err(ResidentCallError::Timeout) => Err(AppErr::new(StatusCode::GATEWAY_TIMEOUT, "timeout")),
        Err(ResidentCallError::Interrupted) => {
            Err(AppErr::new(StatusCode::BAD_GATEWAY, "interrupted"))
        }
        Err(other) => Err(AppErr::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("{other:?}"),
        )),
    }
}

#[kxed::tokio::main]
async fn main() -> kxed::Result<()> {
    let store = std::env::var_os("KXED_RESIDENT_STORE")
        .map(PathBuf::from)
        .expect("KXED_RESIDENT_STORE must point at a shared directory");
    std::fs::create_dir_all(&store)?;
    STORE.set(store).expect("store path is set once");
    App::new()
        .runtime_config(RuntimeConfig::load()?)
        .routes(|router| {
            router.route("/counter/{id}", post(increment));
        })
        .run()
        .await
}
