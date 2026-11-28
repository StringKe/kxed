//! 长推送流的守卫：HTTP drain、身份失效与认证存储持续不可用时结束流并给出终止原因。facade 的 `Sse` 把原因编成 `kxed.drain` 与 `kxed.unauthorized` 事件，`/_rpc` 与 Tauri `Channel` 编成 `error` 帧。

mod credential;
#[cfg(test)]
mod tests;

pub use credential::{idle_ticks, Credential, REVALIDATE_INTERVAL, UNAVAILABLE_GRACE_CHECKS};

use crate::{AppCtx, AppErr, HttpDrainSignal, Identity, StatusCode};
use futures_util::stream::{BoxStream, Stream, StreamExt};
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use tokio::time::Interval;
use tokio_util::sync::CancellationToken;

/// 流被守卫结束的原因。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StreamEnd {
    /// HTTP transport 进入 drain，客户端应重连到其他实例。
    Drained,
    /// 建立时的身份已登出、被撤销或过期。
    Unauthorized,
    /// 认证存储连续 [`UNAVAILABLE_GRACE_CHECKS`] 次复查不可用。
    Unavailable,
}

impl StreamEnd {
    /// 帧内的错误：drain 是 503 `unavailable`，身份失效是 401 `authentication_expired`，存储不可用是 503 `authentication_unavailable`。
    pub fn error(self) -> AppErr {
        match self {
            Self::Drained => AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "the server is draining; call again",
            )
            .with_code("unavailable"),
            Self::Unauthorized => AppErr::new(
                StatusCode::UNAUTHORIZED,
                "the credential expired or was revoked",
            )
            .with_code("authentication_expired"),
            Self::Unavailable => AppErr::authentication_unavailable(),
        }
    }
}

/// 守卫后的一项：原流的元素，或结束原因（之后流结束）。
#[derive(Debug)]
pub enum Guarded<T> {
    Item(T),
    End(StreamEnd),
}

/// `GuardedStream::new(ctx, stream)`：ctx 带身份时发出元素前与空闲期间按认证记录复查，同一条流至多每秒读一次存储，相位按会话错开；
/// 进程注册了 `HttpDrainSignal` 时 drain 立即结束流。原流正常结束时不产出结束原因。
pub struct GuardedStream<T> {
    inner: BoxStream<'static, Guarded<T>>,
}

struct State<T> {
    source: BoxStream<'static, T>,
    drained: Option<CancellationToken>,
    credential: Option<Credential>,
    idle: Interval,
    ended: bool,
}

impl<T: Send + 'static> GuardedStream<T> {
    pub fn new(ctx: &AppCtx, stream: impl Stream<Item = T> + Send + 'static) -> Self {
        Self::guarded(ctx, Credential::of(ctx), stream)
    }

    /// 身份由调用方给出而不取自 ctx：Tauri 本机执行的 ctx 是嵌入进程的，身份来自 `IdentityResolution`。
    pub fn for_identity(
        ctx: &AppCtx,
        identity: Option<Arc<Identity>>,
        stream: impl Stream<Item = T> + Send + 'static,
    ) -> Self {
        let credential = identity.map(|identity| Credential::for_identity(ctx, identity));
        Self::guarded(ctx, credential, stream)
    }

    fn guarded(
        ctx: &AppCtx,
        credential: Option<Credential>,
        stream: impl Stream<Item = T> + Send + 'static,
    ) -> Self {
        let state = State {
            source: stream.boxed(),
            drained: ctx
                .state::<HttpDrainSignal>()
                .map(|signal| signal.0.clone()),
            idle: idle_ticks(credential.as_ref()),
            credential,
            ended: false,
        };
        Self {
            inner: futures_util::stream::unfold(state, next).boxed(),
        }
    }
}

async fn next<T>(mut state: State<T>) -> Option<(Guarded<T>, State<T>)> {
    if state.ended {
        return None;
    }
    let end = loop {
        tokio::select! {
            biased;
            () = drained(state.drained.as_ref()) => break StreamEnd::Drained,
            _ = state.idle.tick(), if state.credential.is_some() => {
                if let Some(Err(error)) = refresh(state.credential.as_mut()).await {
                    break ended_by(&error);
                }
            }
            item = state.source.next() => {
                let item = item?;
                if let Some(credential) = state.credential.as_mut() {
                    if let Err(error) = credential.check().await {
                        break ended_by(&error);
                    }
                }
                return Some((Guarded::Item(item), state));
            }
        }
    };
    state.ended = true;
    Some((Guarded::End(end), state))
}

async fn drained(token: Option<&CancellationToken>) {
    match token {
        Some(token) => token.cancelled().await,
        None => std::future::pending().await,
    }
}

async fn refresh(credential: Option<&mut Credential>) -> Option<Result<(), AppErr>> {
    Some(credential?.refresh().await)
}

fn ended_by(error: &AppErr) -> StreamEnd {
    if error.status() == StatusCode::UNAUTHORIZED {
        StreamEnd::Unauthorized
    } else {
        StreamEnd::Unavailable
    }
}

impl<T> Stream for GuardedStream<T> {
    type Item = Guarded<T>;

    fn poll_next(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<Self::Item>> {
        self.inner.as_mut().poll_next(cx)
    }
}
