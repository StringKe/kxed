use super::{classify, Received, WsFrame};
use crate::handler::AppErr;
use axum::extract::ws::Message;
use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt};
use std::time::Duration;
use tokio::sync::mpsc;

type Item = Result<Option<WsFrame>, AppErr>;
pub(super) type PumpReceiver = mpsc::Receiver<Item>;

/// 只预读一帧：已读未取的入站数据至多一个 message（受升级时的 message 上限约束），
/// handler 不取时读泵停在 reserve 上，TCP 窗口照常把背压传回对端。
const READ_AHEAD_FRAMES: usize = 1;

/// 读泵结束的原因。`IdleTimeout` 表示等待 socket 期间超过读空闲期限没有任何入站帧，host 据此关闭连接。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadPumpExit {
    Ended,
    IdleTimeout,
}

/// tungstenite 只在读 socket 时排队并写出 pong 与 close 回复，所以读侧必须由连接 owner 持续驱动，
/// 不能依赖 handler 恰好停在 `recv` 里。
pub(super) struct ReadPump {
    stream: BoxStream<'static, Result<Message, axum::Error>>,
    frames: mpsc::Sender<Item>,
    idle: Option<Duration>,
}

impl ReadPump {
    pub(super) fn new(
        stream: impl Stream<Item = Result<Message, axum::Error>> + Send + 'static,
        idle: Option<Duration>,
    ) -> (Self, PumpReceiver) {
        let (frames, receiver) = mpsc::channel(READ_AHEAD_FRAMES);
        let pump = Self {
            stream: stream.boxed(),
            frames,
            idle,
        };
        (pump, receiver)
    }

    pub(super) async fn run(mut self) -> ReadPumpExit {
        loop {
            // `Ws` 已被丢弃时没有人取数据帧，仍继续读以应答控制帧，数据帧直接丢弃。
            let permit = self.frames.reserve().await.ok();
            let Some(message) = next_message(&mut self.stream, self.idle).await else {
                if let Some(permit) = permit {
                    permit.send(Ok(None));
                }
                return ReadPumpExit::IdleTimeout;
            };
            match classify(message) {
                Received::Control => {}
                Received::Frame(frame) => {
                    if let Some(permit) = permit {
                        permit.send(Ok(Some(frame)));
                    }
                }
                Received::Closed => {
                    if let Some(permit) = permit {
                        permit.send(Ok(None));
                    }
                    break;
                }
                Received::Failed(error) => {
                    if let Some(permit) = permit {
                        permit.send(Err(error));
                    }
                    break;
                }
            }
        }
        // close 的回复与协议违规排队的 close 帧都要到下一次读才写出；继续读到流结束，不需要 handler 配合。
        while let Some(Some(Ok(_))) = next_message(&mut self.stream, self.idle).await {}
        ReadPumpExit::Ended
    }
}

/// 只在等待 socket 时计时：预读帧未被取走、停在 reserve 上的时间不算对端空闲。
async fn next_message(
    stream: &mut BoxStream<'static, Result<Message, axum::Error>>,
    idle: Option<Duration>,
) -> Option<Option<Result<Message, axum::Error>>> {
    match idle {
        Some(idle) => {
            let deadline = tokio::time::Instant::now() + idle;
            crate::transport::read_before_deadline(deadline, idle, stream.next()).await
        }
        None => Some(stream.next().await),
    }
}
