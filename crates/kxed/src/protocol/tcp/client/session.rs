use std::collections::HashMap;
use std::fmt::Display;
use std::future::Future;
use std::hash::Hash;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use parking_lot::Mutex;
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_util::codec::{Decoder, Encoder, FramedRead, FramedWrite};

use super::io_loop::{
    SubmitGuard, WaiterEntry, WaiterMap, WaiterState, WaiterWriteLifecycle, WriteCommand,
    WriteStatus, remove_waiter_if_token, run_read_loop, run_write_loop, spawn_waiter_reaper,
};
use super::options::{
    TcpClientError, TcpClientOptions, TcpFrameCorrelator, TcpLateResponse, TcpSubmitOutcome,
};
use super::writer::TcpSessionWriter;

/// 单条已建立的出站 TCP 多路复用长连会话。
pub struct TcpClientSession<Req, Resp, Id>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    peer_addr: SocketAddr,
    options: TcpClientOptions,
    window: Arc<Semaphore>,
    waiters: WaiterMap<Id, Resp>,
    next_token: Arc<AtomicU64>,
    correlator: Arc<dyn TcpFrameCorrelator<Req, Resp, Id = Id>>,
    write_tx: mpsc::Sender<WriteCommand<Req>>,
    alive: watch::Receiver<bool>,
    alive_tx: Arc<watch::Sender<bool>>,
    read_task: Arc<Mutex<Option<JoinHandle<()>>>>,
    write_task: Arc<Mutex<Option<JoinHandle<()>>>>,
}

impl<Req, Resp, Id> Clone for TcpClientSession<Req, Resp, Id>
where
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    fn clone(&self) -> Self {
        Self {
            peer_addr: self.peer_addr,
            options: self.options.clone(),
            window: Arc::clone(&self.window),
            waiters: Arc::clone(&self.waiters),
            next_token: Arc::clone(&self.next_token),
            correlator: Arc::clone(&self.correlator),
            write_tx: self.write_tx.clone(),
            alive: self.alive.clone(),
            alive_tx: Arc::clone(&self.alive_tx),
            read_task: Arc::clone(&self.read_task),
            write_task: Arc::clone(&self.write_task),
        }
    }
}

impl<Req, Resp, Id> TcpClientSession<Req, Resp, Id>
where
    Req: Send + 'static,
    Resp: Send + 'static,
    Id: Eq + Hash + Clone + Send + Sync + 'static,
{
    /// 连接对端并按给定 codec 与关联器启动读写循环，同时返回服务端主动推送帧接收端。
    pub async fn connect<C, F, Cor>(
        target: SocketAddr,
        codec_factory: F,
        correlator: Cor,
        options: TcpClientOptions,
    ) -> Result<(Self, mpsc::Receiver<Resp>), TcpClientError>
    where
        F: Fn() -> C,
        C: Decoder<Item = Resp> + Encoder<Req> + Send + 'static,
        <C as Decoder>::Error: Display + Send,
        <C as Encoder<Req>>::Error: Display + Send,
        Cor: TcpFrameCorrelator<Req, Resp, Id = Id>,
    {
        let stream = tokio::time::timeout(options.connect_timeout, TcpStream::connect(target))
            .await
            .map_err(|_| TcpClientError::ConnectTimeout(options.connect_timeout))??;
        let _ = stream.set_nodelay(options.nodelay);
        let peer_addr = stream.peer_addr().unwrap_or(target);
        Ok(Self::from_stream(
            stream,
            peer_addr,
            codec_factory,
            Arc::new(correlator),
            options,
        ))
    }

    pub(crate) fn from_stream<C, F>(
        stream: TcpStream,
        peer_addr: SocketAddr,
        codec_factory: F,
        correlator: Arc<dyn TcpFrameCorrelator<Req, Resp, Id = Id>>,
        options: TcpClientOptions,
    ) -> (Self, mpsc::Receiver<Resp>)
    where
        F: Fn() -> C,
        C: Decoder<Item = Resp> + Encoder<Req> + Send + 'static,
        <C as Decoder>::Error: Display + Send,
        <C as Encoder<Req>>::Error: Display + Send,
    {
        let (read_half, write_half) = stream.into_split();
        let framed_read = FramedRead::new(read_half, codec_factory());
        let framed_write = FramedWrite::new(write_half, codec_factory());

        let (write_tx, write_rx) = mpsc::channel(options.write_queue_capacity);
        let (push_tx, push_rx) = mpsc::channel(options.push_queue_capacity);
        let (alive_tx, alive_rx) = watch::channel(true);
        let alive_tx = Arc::new(alive_tx);
        let waiters: WaiterMap<Id, Resp> = Arc::new(Mutex::new(HashMap::new()));
        let window = Arc::new(Semaphore::new(options.max_in_flight));

        let read_handle = tokio::spawn(run_read_loop(
            framed_read,
            Arc::clone(&correlator),
            Arc::clone(&waiters),
            push_tx,
            Arc::clone(&alive_tx),
        ));
        let write_handle = tokio::spawn(run_write_loop(
            framed_write,
            write_rx,
            Arc::clone(&alive_tx),
            Arc::clone(&waiters),
        ));

        let session = Self {
            peer_addr,
            options,
            window,
            waiters,
            next_token: Arc::new(AtomicU64::new(1)),
            correlator,
            write_tx,
            alive: alive_rx,
            alive_tx,
            read_task: Arc::new(Mutex::new(Some(read_handle))),
            write_task: Arc::new(Mutex::new(Some(write_handle))),
        };
        (session, push_rx)
    }

    pub fn peer_addr(&self) -> SocketAddr {
        self.peer_addr
    }

    pub fn is_alive(&self) -> bool {
        *self.alive.borrow()
    }

    pub fn in_flight(&self) -> usize {
        self.options
            .max_in_flight
            .saturating_sub(self.window.available_permits())
    }

    pub fn writer(&self) -> TcpSessionWriter<Req> {
        TcpSessionWriter {
            write_tx: self.write_tx.clone(),
            alive: self.alive.clone(),
        }
    }

    /// 等待当前会话断开。
    pub async fn closed(&self) {
        let mut rx = self.alive.clone();
        while *rx.borrow() {
            if rx.changed().await.is_err() {
                break;
            }
        }
    }

    /// 发送单向帧，不占滑动窗口也不等待回包。
    pub async fn send_one_way(&self, request: Req) -> Result<(), TcpClientError> {
        self.writer().send(request).await
    }

    /// 提交带关联 ID 的请求：受滑动窗口限制，精确区分 `NotSent` 与 `Unknown(Option<TcpLateResponse>)`。
    pub async fn submit(&self, request: Req) -> Result<TcpSubmitOutcome<Resp>, TcpClientError> {
        let id = self
            .correlator
            .request_id(&request)
            .ok_or(TcpClientError::MissingCorrelationId)?;
        if !self.is_alive() {
            return Ok(TcpSubmitOutcome::NotSent);
        }

        let permit = match Arc::clone(&self.window).acquire_owned().await {
            Ok(permit) => permit,
            Err(_) => return Ok(TcpSubmitOutcome::NotSent),
        };
        let write_permit = match self.write_tx.reserve().await {
            Ok(permit) => permit,
            Err(_) => return Ok(TcpSubmitOutcome::NotSent),
        };
        if !self.is_alive() {
            return Ok(TcpSubmitOutcome::NotSent);
        }

        let token = self.next_token.fetch_add(1, Ordering::Relaxed);
        let (resp_tx, resp_rx) = oneshot::channel();
        {
            let mut map = self.waiters.lock();
            if map.contains_key(&id) {
                return Err(TcpClientError::DuplicateCorrelationId);
            }
            map.insert(
                id.clone(),
                WaiterEntry {
                    token,
                    state: WaiterState::PendingWrite(resp_tx),
                    _permit: permit,
                },
            );
        }

        let mut guard = SubmitGuard {
            waiters: Arc::clone(&self.waiters),
            alive: self.alive.clone(),
            id: id.clone(),
            token,
            grace: self.options.late_response_grace,
            settled: false,
        };

        let (status_tx, status_rx) = oneshot::channel();
        write_permit.send(WriteCommand {
            request,
            status: status_tx,
            lifecycle: Some(Box::new(WaiterWriteLifecycle {
                waiters: Arc::clone(&self.waiters),
                alive_tx: Arc::clone(&self.alive_tx),
                id: id.clone(),
                token,
                grace: self.options.late_response_grace,
            })),
        });

        match status_rx.await {
            Ok(WriteStatus::Sent) => {}
            Ok(WriteStatus::NotSent) | Err(_) => {
                remove_waiter_if_token(&self.waiters, &id, token);
                guard.settled = true;
                return Ok(TcpSubmitOutcome::NotSent);
            }
            Ok(WriteStatus::WriteError) => {
                remove_waiter_if_token(&self.waiters, &id, token);
                guard.settled = true;
                return Ok(TcpSubmitOutcome::Unknown(None));
            }
        }

        self.await_response(id, token, resp_rx, &mut guard).await
    }

    async fn await_response(
        &self,
        id: Id,
        token: u64,
        mut resp_rx: oneshot::Receiver<Resp>,
        guard: &mut SubmitGuard<Id, Resp>,
    ) -> Result<TcpSubmitOutcome<Resp>, TcpClientError> {
        match tokio::time::timeout(self.options.response_timeout, &mut resp_rx).await {
            Ok(Ok(response)) => {
                guard.settled = true;
                Ok(TcpSubmitOutcome::Response(response))
            }
            Ok(Err(_)) => {
                guard.settled = true;
                Ok(TcpSubmitOutcome::Unknown(None))
            }
            Err(_) => {
                if self.options.late_response_grace.is_zero() || !self.is_alive() {
                    remove_waiter_if_token(&self.waiters, &id, token);
                    guard.settled = true;
                    return Ok(TcpSubmitOutcome::Unknown(None));
                }
                let grace = self.options.late_response_grace;
                let reaper = spawn_waiter_reaper(
                    Arc::clone(&self.waiters),
                    self.alive.clone(),
                    id,
                    token,
                    grace,
                );
                guard.settled = true;
                Ok(TcpSubmitOutcome::Unknown(Some(TcpLateResponse::new(
                    resp_rx, grace, reaper,
                ))))
            }
        }
    }

    /// 关闭底层读写任务，不执行应用层退登。
    pub async fn close(&self) {
        self.mark_closed();
        self.abort_tasks();
    }

    /// 先在 `logout_timeout` 内执行优雅退登钩子，再关闭底层连接。
    pub async fn close_with_logout<F, Fut>(&self, logout: F)
    where
        F: FnOnce(TcpSessionWriter<Req>) -> Fut,
        Fut: Future<Output = ()>,
    {
        if self.is_alive() {
            let _ = tokio::time::timeout(self.options.logout_timeout, logout(self.writer())).await;
        }
        self.close().await;
    }

    fn mark_closed(&self) {
        let _ = self.alive_tx.send(false);
        self.waiters.lock().clear();
    }

    fn abort_tasks(&self) {
        if let Some(task) = self.read_task.lock().take() {
            task.abort();
        }
        if let Some(task) = self.write_task.lock().take() {
            task.abort();
        }
    }
}
