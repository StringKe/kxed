use super::{classify, Received, WsFrame};
use crate::handler::AppErr;
use axum::extract::ws::Message;
use futures_util::stream::BoxStream;
use futures_util::{Stream, StreamExt};
use tokio::sync::mpsc;

type Item = Result<Option<WsFrame>, AppErr>;
pub(super) type PumpReceiver = mpsc::Receiver<Item>;

/// 只预读一帧：已读未取的入站数据至多一个 message（受升级时的 message 上限约束），
/// handler 不取时读泵停在 reserve 上，TCP 窗口照常把背压传回对端。
const READ_AHEAD_FRAMES: usize = 1;

/// tungstenite 只在读 socket 时排队并写出 pong 与 close 回复，所以读侧必须由连接 owner 持续驱动，
/// 不能依赖 handler 恰好停在 `recv` 里。
pub(super) struct ReadPump {
    stream: BoxStream<'static, Result<Message, axum::Error>>,
    frames: mpsc::Sender<Item>,
}

impl ReadPump {
    pub(super) fn new(
        stream: impl Stream<Item = Result<Message, axum::Error>> + Send + 'static,
    ) -> (Self, PumpReceiver) {
        let (frames, receiver) = mpsc::channel(READ_AHEAD_FRAMES);
        let pump = Self {
            stream: stream.boxed(),
            frames,
        };
        (pump, receiver)
    }

    pub(super) async fn run(mut self) {
        loop {
            // `Ws` 已被丢弃时没有人取数据帧，仍继续读以应答控制帧，数据帧直接丢弃。
            let permit = self.frames.reserve().await.ok();
            match classify(self.stream.next().await) {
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
        while let Some(Ok(_)) = self.stream.next().await {}
    }
}
