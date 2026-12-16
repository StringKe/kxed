use std::fmt::Display;
use std::future::Future;
use std::hash::Hash;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use parking_lot::RwLock;
use tokio::net::TcpStream;
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_util::codec::{Decoder, Encoder};

use super::options::{TcpClientError, TcpClientOptions, TcpFrameCorrelator, TcpSubmitOutcome};
use super::session::{TcpClientSession, TcpSessionWriter};

type BoxFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;
type OnConnectedHook<Req, Resp, Id> =
    Arc<dyn Fn(TcpClientSession<Req, Resp, Id>) -> BoxFuture<Result<(), String>> + Send + Sync>;
type OnLogoutHook<Req> = Arc<dyn Fn(TcpSessionWriter<Req>) -> BoxFuture<()> + Send + Sync>;

/// 带自动退避重连与生命周期钩子的出站 TCP 长连客户端。
pub struct TcpClient<Req, Resp, Id>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    active: Arc<RwLock<Option<TcpClientSession<Req, Resp, Id>>>>,
    connected_rx: watch::Receiver<bool>,
    shutdown_tx: watch::Sender<bool>,
    supervisor: Arc<parking_lot::Mutex<Option<JoinHandle<()>>>>,
}

impl<Req, Resp, Id> Clone for TcpClient<Req, Resp, Id>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            active: Arc::clone(&self.active),
            connected_rx: self.connected_rx.clone(),
            shutdown_tx: self.shutdown_tx.clone(),
            supervisor: Arc::clone(&self.supervisor),
        }
    }
}

impl<Req, Resp, Id> TcpClient<Req, Resp, Id>
where
    Req: Send + 'static,
    Resp: Send + 'static,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    /// 启动后台监管循环：建连、触发初始化钩子、透传推送帧并在断线后指数退避重连。
    pub fn spawn<C, F, Cor>(
        target: SocketAddr,
        codec_factory: F,
        correlator: Cor,
        options: TcpClientOptions,
    ) -> (Self, mpsc::Receiver<Resp>)
    where
        F: Fn() -> C + Send + Sync + 'static,
        C: Decoder<Item = Resp> + Encoder<Req> + Send + 'static,
        <C as Decoder>::Error: Display + Send,
        <C as Encoder<Req>>::Error: Display + Send,
        Cor: TcpFrameCorrelator<Req, Resp, Id = Id>,
    {
        Self::spawn_with_hooks(target, codec_factory, correlator, options, None, None)
    }

    /// 与 [`Self::spawn`] 相同，额外挂接每次建连后的初始化钩子与关闭时的优雅退登钩子。
    pub fn spawn_with_hooks<C, F, Cor>(
        target: SocketAddr,
        codec_factory: F,
        correlator: Cor,
        options: TcpClientOptions,
        on_connected: Option<OnConnectedHook<Req, Resp, Id>>,
        on_logout: Option<OnLogoutHook<Req>>,
    ) -> (Self, mpsc::Receiver<Resp>)
    where
        F: Fn() -> C + Send + Sync + 'static,
        C: Decoder<Item = Resp> + Encoder<Req> + Send + 'static,
        <C as Decoder>::Error: Display + Send,
        <C as Encoder<Req>>::Error: Display + Send,
        Cor: TcpFrameCorrelator<Req, Resp, Id = Id>,
    {
        let (push_tx, push_rx) = mpsc::channel(options.push_queue_capacity);
        let (connected_tx, connected_rx) = watch::channel(false);
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let active: Arc<RwLock<Option<TcpClientSession<Req, Resp, Id>>>> =
            Arc::new(RwLock::new(None));
        let correlator: Arc<dyn TcpFrameCorrelator<Req, Resp, Id = Id>> = Arc::new(correlator);

        let handle = tokio::spawn(run_supervisor(SupervisorArgs {
            target,
            codec_factory: Arc::new(codec_factory),
            correlator,
            options,
            active: Arc::clone(&active),
            push_tx,
            connected_tx,
            shutdown_rx,
            on_connected,
            on_logout,
            _codec: std::marker::PhantomData,
        }));

        let client = Self {
            active,
            connected_rx,
            shutdown_tx,
            supervisor: Arc::new(parking_lot::Mutex::new(Some(handle))),
        };
        (client, push_rx)
    }

    pub fn is_connected(&self) -> bool {
        *self.connected_rx.borrow()
    }

    pub fn in_flight(&self) -> usize {
        self.active
            .read()
            .as_ref()
            .map_or(0, TcpClientSession::in_flight)
    }

    /// 等待直到至少建立一次可用连接或客户端关闭。
    pub async fn wait_connected(&self) -> Result<(), TcpClientError> {
        let mut rx = self.connected_rx.clone();
        while !*rx.borrow() {
            if *self.shutdown_tx.borrow() {
                return Err(TcpClientError::Closed);
            }
            if rx.changed().await.is_err() {
                return Err(TcpClientError::Closed);
            }
        }
        Ok(())
    }

    /// 在当前活跃会话上提交请求；未连上时直接返回 [`TcpSubmitOutcome::NotSent`]。
    pub async fn submit(&self, request: Req) -> Result<TcpSubmitOutcome<Resp>, TcpClientError> {
        let session = self.active.read().clone();
        let Some(session) = session else {
            return Ok(TcpSubmitOutcome::NotSent);
        };
        session.submit(request).await
    }

    /// 在当前活跃会话上发送单向帧。
    pub async fn send_one_way(&self, request: Req) -> Result<(), TcpClientError> {
        let session = self.active.read().clone().ok_or(TcpClientError::Closed)?;
        session.send_one_way(request).await
    }

    /// 触发优雅退登并停止后台重连循环。
    pub async fn close(&self) {
        let _ = self.shutdown_tx.send(true);
        let handle = self.supervisor.lock().take();
        if let Some(handle) = handle {
            let _ = handle.await;
        }
    }
}

struct SupervisorArgs<C, F, Req, Resp, Id>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    target: SocketAddr,
    codec_factory: Arc<F>,
    correlator: Arc<dyn TcpFrameCorrelator<Req, Resp, Id = Id>>,
    options: TcpClientOptions,
    active: Arc<RwLock<Option<TcpClientSession<Req, Resp, Id>>>>,
    push_tx: mpsc::Sender<Resp>,
    connected_tx: watch::Sender<bool>,
    shutdown_rx: watch::Receiver<bool>,
    on_connected: Option<OnConnectedHook<Req, Resp, Id>>,
    on_logout: Option<OnLogoutHook<Req>>,
    _codec: std::marker::PhantomData<fn() -> C>,
}

async fn run_supervisor<C, F, Req, Resp, Id>(mut args: SupervisorArgs<C, F, Req, Resp, Id>)
where
    F: Fn() -> C + Send + Sync + 'static,
    C: Decoder<Item = Resp> + Encoder<Req> + Send + 'static,
    <C as Decoder>::Error: Display + Send,
    <C as Encoder<Req>>::Error: Display + Send,
    Req: Send + 'static,
    Resp: Send + 'static,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    let mut failures: u32 = 0;

    loop {
        if *args.shutdown_rx.borrow() {
            break;
        }
        let connect = tokio::time::timeout(
            args.options.connect_timeout,
            TcpStream::connect(args.target),
        );
        let stream = tokio::select! {
            _ = wait_shutdown(&mut args.shutdown_rx) => break,
            result = connect => match result {
                Ok(Ok(stream)) => stream,
                Ok(Err(error)) => {
                    tracing::warn!(error = %error, target = %args.target, "tcp client connect failed");
                    if !sleep_backoff(&args.options, failures, &mut args.shutdown_rx).await {
                        break;
                    }
                    failures = failures.saturating_add(1);
                    continue;
                }
                Err(_) => {
                    tracing::warn!(target = %args.target, "tcp client connect timed out");
                    if !sleep_backoff(&args.options, failures, &mut args.shutdown_rx).await {
                        break;
                    }
                    failures = failures.saturating_add(1);
                    continue;
                }
            },
        };
        let _ = stream.set_nodelay(args.options.nodelay);
        let peer = stream.peer_addr().unwrap_or(args.target);
        let (session, mut session_push_rx) = TcpClientSession::from_stream(
            stream,
            peer,
            || (args.codec_factory)(),
            Arc::clone(&args.correlator),
            args.options.clone(),
        );

        let forward_tx = args.push_tx.clone();
        let forwarder = tokio::spawn(async move {
            while let Some(frame) = session_push_rx.recv().await {
                if forward_tx.send(frame).await.is_err() {
                    break;
                }
            }
        });

        if let Some(hook) = &args.on_connected {
            if let Err(reason) = hook(session.clone()).await {
                tracing::warn!(reason = %reason, target = %args.target, "tcp client on_connected hook failed");
                session.close().await;
                forwarder.abort();
                if !sleep_backoff(&args.options, failures, &mut args.shutdown_rx).await {
                    break;
                }
                failures = failures.saturating_add(1);
                continue;
            }
        }

        failures = 0;
        *args.active.write() = Some(session.clone());
        let _ = args.connected_tx.send(true);

        let graceful = tokio::select! {
            () = session.closed() => false,
            () = wait_shutdown(&mut args.shutdown_rx) => true,
        };

        *args.active.write() = None;
        let _ = args.connected_tx.send(false);

        if graceful {
            if let Some(logout) = &args.on_logout {
                let logout = Arc::clone(logout);
                session
                    .close_with_logout(move |writer| logout(writer))
                    .await;
            } else {
                session.close().await;
            }
            forwarder.abort();
            break;
        }

        session.close().await;
        forwarder.abort();
        if !sleep_backoff(&args.options, failures, &mut args.shutdown_rx).await {
            break;
        }
        failures = failures.saturating_add(1);
    }

    *args.active.write() = None;
    let _ = args.connected_tx.send(false);
}

async fn wait_shutdown(rx: &mut watch::Receiver<bool>) {
    while !*rx.borrow() {
        if rx.changed().await.is_err() {
            break;
        }
    }
}

async fn sleep_backoff(
    options: &TcpClientOptions,
    attempt: u32,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> bool {
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos() as u64);
    let delay = options.reconnect_policy.delay_for_attempt(attempt, seed);
    tokio::select! {
        () = tokio::time::sleep(delay) => true,
        () = wait_shutdown(shutdown_rx) => false,
    }
}
