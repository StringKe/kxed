use super::support::{runtime_config, text, IO_LIMIT};
use crate::load::{CallFuture, Client, Outcome, Target};
use kxed::axum::http::StatusCode;
use kxed::serde::{Deserialize, Serialize};
use kxed::{dispatch, App, AppErr};

#[derive(Serialize, Deserialize)]
#[serde(crate = "kxed::serde")]
struct Echo {
    sequence: u64,
}

#[dispatch(kind = 64131)]
async fn s15_echo(echo: Echo) -> Result<Echo, AppErr> {
    Ok(echo)
}

/// kxed 模式调用 `#[dispatch]` 函数，经 Fabric 放置与本机执行返回（D 门禁的 Dispatch 模式，不含计算）；tokio 模式是 `tokio::spawn` 后等待 JoinHandle，差值是一次 dispatch 编解码与投递的开销。
pub(super) async fn setup(mode: String) -> Result<Target, String> {
    let (spawn, stop): (bool, crate::load::StopFuture) = match mode.as_str() {
        "kxed" => {
            let running = App::new()
                .runtime_config(runtime_config(&[])?)
                .start()
                .await
                .map_err(text)?;
            (
                false,
                Box::pin(async move { running.shutdown().await.map_err(text) }),
            )
        }
        "tokio" => (true, Box::pin(async { Ok(()) })),
        other => return Err(format!("S15 has no mode {other}")),
    };
    Ok(Target::new(
        move || {
            Box::pin(async move { Ok(Box::new(Call { spawn, sequence: 0 }) as Box<dyn Client>) })
        },
        stop,
    ))
}

struct Call {
    spawn: bool,
    sequence: u64,
}

impl Client for Call {
    fn call(&mut self) -> CallFuture<'_> {
        Box::pin(async move {
            self.sequence += 1;
            let sequence = self.sequence;
            let reply = if self.spawn {
                tokio::spawn(async move { Echo { sequence } })
                    .await
                    .map_err(text)?
            } else {
                match tokio::time::timeout(IO_LIMIT, s15_echo(Echo { sequence }))
                    .await
                    .map_err(|_| format!("dispatch {sequence} timed out"))?
                {
                    Ok(reply) => reply,
                    Err(error) if error.status() == StatusCode::SERVICE_UNAVAILABLE => {
                        return Ok(Outcome::Rejected)
                    }
                    Err(error) => return Err(format!("dispatch {sequence}: {error}")),
                }
            };
            if reply.sequence != sequence {
                return Err(format!("dispatch {sequence} returned {}", reply.sequence));
            }
            Ok(Outcome::Accepted)
        })
    }
}
