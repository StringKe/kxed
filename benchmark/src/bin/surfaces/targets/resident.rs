use super::support::{runtime_config, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, Target};
use kxed::serde::{Deserialize, Serialize};
use kxed::{App, ResidentCallError, ResidentCtx, ResidentFuture, ResidentId, ResidentService};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
struct Bump;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
struct Count(u64);

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
struct CounterError;

/// 状态只在内存里从 0 起算：本面测调用路径，不测存储；`idle = "0s"` 保证测量期间不被停用后清零。
struct Counter {
    value: u64,
}

#[kxed::resident(
    namespace = "kxed.surfaces.counter",
    call = Bump,
    reply = Count,
    error = CounterError,
    max_call = 64,
    max_reply = 64,
    idle = "0s",
)]
impl kxed::Resident for Counter {
    fn activate(_ctx: ResidentCtx) -> ResidentFuture<'static, Result<Self, CounterError>> {
        Box::pin(async { Ok(Counter { value: 0 }) })
    }

    fn handle<'a>(
        &'a mut self,
        _call: Bump,
        _ctx: &'a ResidentCtx,
    ) -> ResidentFuture<'a, Result<Count, CounterError>> {
        Box::pin(async move {
            self.value += 1;
            Ok(Count(self.value))
        })
    }
}

/// 每条客户端独占一个 id，测的是同一实体 mailbox 的串行路径；N=1 进程内调用不经 Fabric。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    if mode != "kxed" {
        return Err(format!("S13 has no mode {mode}"));
    }
    let running = App::new()
        .runtime_config(runtime_config(&[])?)
        .start()
        .await
        .map_err(text)?;
    let service = match running.state::<ResidentService>() {
        Some(service) => service,
        None => {
            let _ = running.shutdown().await;
            return Err("App omitted ResidentService".into());
        }
    };
    let serial = Arc::new(AtomicU64::new(0));
    let stop: crate::load::StopFuture =
        Box::pin(async move { running.shutdown().await.map_err(text) });
    Ok(Target::new(
        move || {
            let service = service.clone();
            let key = serial.fetch_add(1, Ordering::Relaxed);
            Box::pin(async move {
                let id = ResidentId::new(format!("surface-{key}")).map_err(text)?;
                Ok(Box::new(Caller {
                    service,
                    id,
                    expected: 0,
                }) as Box<dyn Client>)
            })
        },
        stop,
    ))
}

struct Caller {
    service: Arc<ResidentService>,
    id: ResidentId,
    expected: u64,
}

impl Client for Caller {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            let resident = self.service.of::<Counter>(self.id.clone());
            let reply = tokio::time::timeout(IO_LIMIT, resident.call(Bump))
                .await
                .map_err(|_| "resident call timed out".to_string())?;
            match reply {
                Ok(Count(value)) if value == self.expected + 1 => {
                    self.expected = value;
                    Ok(Outcome::Accepted)
                }
                // 串行路径上每次调用恰好加一，跳号或回退说明实例被重建或答复错位。
                Ok(Count(value)) => Err(format!(
                    "resident {} replied {value}, expected {}",
                    self.id.as_str(),
                    self.expected + 1
                )),
                Err(ResidentCallError::Busy) => Ok(Outcome::Rejected),
                Err(other) => Err(format!("resident call: {other:?}")),
            }
        })
    }
}
