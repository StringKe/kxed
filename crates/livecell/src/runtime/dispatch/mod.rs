mod event;
mod failure;
mod field_writes;
mod notification;
mod part;
mod query;
mod render_effect;

use super::{
    FrameSink, LivecellLimits, LivecellRuntime, PageState, ProcessedOutcome, RuntimeError, unwind,
};
use crate::{ClientKind, ClientMessage, DecodedMessage, PROTOCOL_VERSION, ServerMessage, Viewer};
pub(super) use failure::WrittenFieldFailure;
pub(super) use field_writes::write_fields;
pub(super) use part::update_event;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::sync::mpsc::UnboundedSender;
use tokio::time::Instant;

/// 命令内的导航 mount 以命令截止时刻为期限，超时后的收尾是同步的；外层期限多留这一段，保证 mount 超时先判定，组件交给释放队列并计入 `mount_timeout_total`，当前 page 保持原状。
pub(super) const MOUNT_VERDICT_GRACE: Duration = Duration::from_millis(100);

/// `handle_encoded` 与 `handle_decoded` 的结果：`bytes` 是 `response` 经 `encode_response` 判定后的编码，可直接发送。
#[derive(Debug, PartialEq)]
pub struct EncodedResponse {
    pub response: Arc<ServerMessage>,
    pub bytes: Vec<u8>,
}

/// 事件、查询与通知命令在收尾时已编码一次，`encoded` 带着这份字节；重放与导航结果没有。
pub(super) struct Handled {
    response: Arc<ServerMessage>,
    encoded: Option<Vec<u8>>,
}

impl From<Arc<ServerMessage>> for Handled {
    fn from(response: Arc<ServerMessage>) -> Self {
        Self {
            response,
            encoded: None,
        }
    }
}

impl LivecellRuntime {
    pub async fn handle(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
    ) -> Result<ServerMessage, RuntimeError> {
        let message = self.checked(message)?;
        let handled = self.handle_command(message, viewer, None).await?;
        Ok(Arc::unwrap_or_clone(handled.response))
    }

    /// 判定与 `handle` 相同；宿主发送时用 `bytes`，避免对同一条响应重复编码。
    pub async fn handle_encoded(
        &self,
        message: ClientMessage,
        viewer: &Viewer,
    ) -> Result<EncodedResponse, RuntimeError> {
        let message = self.checked(message)?;
        self.handle_decoded(message, viewer).await
    }

    /// 与 `handle_encoded` 相同，命令已由 `decode_command` 或 `check_command` 校验过。
    pub async fn handle_decoded(
        &self,
        message: DecodedMessage,
        viewer: &Viewer,
    ) -> Result<EncodedResponse, RuntimeError> {
        self.handle_command_encoded(message, viewer, None).await
    }

    /// 与 `handle_decoded` 相同，另把事件中途 `EventCtx::append_html` 的帧写进 `frames`。宿主在命令执行期间把收到的帧写给浏览器，命令返回后先写完 `frames` 里剩下的帧再写回执；不传时这些片段随回执送达。
    pub async fn handle_decoded_with_frames(
        &self,
        message: DecodedMessage,
        viewer: &Viewer,
        frames: UnboundedSender<EncodedResponse>,
    ) -> Result<EncodedResponse, RuntimeError> {
        self.handle_command_encoded(message, viewer, Some(frames))
            .await
    }

    async fn handle_command_encoded(
        &self,
        message: DecodedMessage,
        viewer: &Viewer,
        frames: Option<UnboundedSender<EncodedResponse>>,
    ) -> Result<EncodedResponse, RuntimeError> {
        let Handled { response, encoded } = self.handle_command(message, viewer, frames).await?;
        let bytes = match encoded {
            Some(bytes) => bytes,
            None => super::outbound::encode_response(&response, &self.inner.config)?,
        };
        Ok(EncodedResponse { response, bytes })
    }

    fn checked(&self, message: ClientMessage) -> Result<DecodedMessage, RuntimeError> {
        self.check_command(message)
            .map_err(|_| RuntimeError::InvalidMessage)
    }

    async fn handle_command(
        &self,
        message: DecodedMessage,
        viewer: &Viewer,
        frames: Option<UnboundedSender<EncodedResponse>>,
    ) -> Result<Handled, RuntimeError> {
        let page = self
            .inner
            .pages
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&message.page)
            .cloned();
        let page = match page {
            Some(cell) if !self.expire_cell_if_stale(&message.page, &cell) => Some(cell),
            _ => None,
        };
        if let Some(response) = self.replay_retired(&message, viewer).await {
            return response.map(Handled::from);
        }
        let page = page.ok_or(RuntimeError::PageNotFound)?;
        // 凭据与排队名额都在等页锁之前判定：慢 page 的锁队列只容纳本页持有者的有限条命令。
        page.authorize(&message.connection, &message.csrf, viewer)?;
        // Navigate 的目标由导航自己裁决；Drop 是 pagehide 回收，撤权后也要能释放。
        if matches!(message.kind, ClientKind::Event | ClientKind::Query) {
            self.authorize_page(&page, viewer).await?;
        }
        let _queued = page
            .enqueue(
                self.inner.config.max_queued_commands_per_page,
                self.inner.config.max_queued_commands_per_session,
            )
            .inspect_err(|_| {
                self.inner
                    .counters
                    .command_busy
                    .fetch_add(1, Ordering::Relaxed);
            })?;
        // 等页锁与执行共用一个截止时刻：命令总耗时以 command_timeout 加 mount 判定余量为界。
        let deadline = Instant::now() + self.inner.config.command_timeout;
        let mut state = self.lock_until(&page, &message.page, deadline).await?;
        // 排在摘除它的命令后面：原命令已在释放锁前写入 retired，同一 event_id 的重放据此拿回原结果。
        if state.retired {
            drop(state);
            return self
                .replay_retired(&message, viewer)
                .await
                .map_or(Err(RuntimeError::PageNotFound), |response| {
                    response.map(Handled::from)
                });
        }
        // 排队耗掉过半期限的命令不执行：执行到期会摘除 page，而这时的超时只因排队，回 Busy 让浏览器重发。
        // Drop 是不重发的 pagehide beacon，照常执行。
        if message.kind != ClientKind::Drop
            && deadline.saturating_duration_since(Instant::now())
                < self.inner.config.command_timeout / 2
        {
            drop(state);
            return Err(self.queued_past_half_deadline(&message.page));
        }
        let page_token = message.page.clone();
        let kind = message.kind;
        // 在仍持有页锁时收口 panic：排队的同一 event_id 拿到锁时只能看到已摘除的 page。
        let outcome = tokio::time::timeout_at(
            deadline + MOUNT_VERDICT_GRACE,
            unwind::guarded(self.dispatch_live(message, &mut state, viewer, deadline, frames)),
        )
        .await;
        let result = match outcome {
            Ok(Ok(outcome)) => outcome,
            Ok(Err(_)) => Err(self.retire_panicked(&page_token, &mut state, kind).await),
            Err(_) => Err(self.retire_timed_out(&page_token, &mut state, kind).await),
        };
        let written_failure = state.written_failure.take();
        drop(state);
        if let Some(failure) = written_failure {
            self.warn_written_failure(failure);
        }
        result
    }

    async fn dispatch_live(
        &self,
        message: DecodedMessage,
        state: &mut PageState,
        viewer: &Viewer,
        deadline: Instant,
        frames: Option<UnboundedSender<EncodedResponse>>,
    ) -> Result<Handled, RuntimeError> {
        let viewer = &viewer.clone().with_page_meta_from(&state.viewer);
        if message.kind == ClientKind::Query {
            state
                .component
                .authorize_query(viewer)
                .await
                .map_err(RuntimeError::Component)?;
        }
        if let Some(processed) = state.processed.get(message.event_id.as_str()) {
            if processed.matches(&message) {
                self.inner.touch_page(&state.session, &message.page)?;
                return Ok(processed.outcome.clone().into());
            }
            return Err(RuntimeError::EventIdConflict);
        }
        // Drop 由 pagehide beacon 发出，可能带着在途命令推进前的 revision；
        // 凭据已在取锁后校验，按 revision 拒绝只会让 page 滞留到 resume_idle_timeout。
        if state.revision != message.revision && message.kind != ClientKind::Drop {
            return Err(RuntimeError::Revision {
                expected: state.revision,
                actual: message.revision,
            });
        }
        self.inner.touch_page(&state.session, &message.page)?;
        if message.kind == ClientKind::Navigate {
            let revision = state.revision;
            let Some(response) = self
                .navigate(
                    &message.page,
                    state,
                    &message.event_id,
                    &message.target,
                    deadline,
                )
                .await?
            else {
                return self
                    .reload_response(&message.page, &message.event_id, revision, &message.target)
                    .map(|response| Arc::new(response).into());
            };
            let viewer = state.viewer.clone();
            return Ok(self.remember_retired(message, viewer, response).into());
        }
        if message.kind == ClientKind::Drop {
            let response = ServerMessage {
                version: PROTOCOL_VERSION,
                page: message.page.clone(),
                connection: None,
                csrf: None,
                event_id: Some(message.event_id.clone()),
                revision: state.revision,
                returns: Vec::new(),
                dispatches: Vec::new(),
                error: None,
                assets: Vec::new(),
                effects: Vec::new(),
            };
            self.retire_locked(&message.page, state).await?;
            return Ok(self
                .remember_retired(message, viewer.clone(), response)
                .into());
        }
        if message.kind == ClientKind::Query {
            return self.handle_query(message, state, viewer).await;
        }
        if message.kind == ClientKind::Event {
            let frames = frames.map(|sender| {
                FrameSink::new(
                    sender,
                    self.inner.clone(),
                    message.page.clone(),
                    state.revision,
                )
            });
            return self
                .handle_event(message, state, viewer, deadline, frames)
                .await;
        }
        Err(RuntimeError::UnsupportedKind)
    }

    async fn replay_retired(
        &self,
        message: &ClientMessage,
        viewer: &Viewer,
    ) -> Option<Result<Arc<ServerMessage>, RuntimeError>> {
        let response = match self.retired_response(message, viewer)? {
            Ok(response) => response,
            Err(error) => return Some(Err(error)),
        };
        if response.page != message.page {
            self.expire_page_if_stale(&response.page);
            if let Err(error) = self.touch_retired_page(&response.page, viewer).await {
                return Some(Err(error));
            }
        }
        Some(Ok(response))
    }
}

/// 去重环与调用方共享同一份响应，计长直接用解码时的命令长度与收尾时的编码长度。
pub(super) fn remember_processed(
    state: &mut PageState,
    message: DecodedMessage,
    (response, encoded): (ServerMessage, Vec<u8>),
    limits: &LivecellLimits,
) -> Handled {
    let bytes = message.bytes() + encoded.len();
    let message = message.into_message();
    let response = Arc::new(response);
    state.processed.push(
        message.event_id.clone(),
        ProcessedOutcome::from_message(message, response.clone()),
        bytes,
        limits.max_dedup_events,
        limits.max_processed_bytes,
    );
    Handled {
        response,
        encoded: Some(encoded),
    }
}

impl ProcessedOutcome {
    pub(in crate::runtime) fn from_message(
        message: ClientMessage,
        outcome: Arc<ServerMessage>,
    ) -> Self {
        Self {
            revision: message.revision,
            kind: message.kind,
            target: message.target,
            payload: message.payload,
            updates: message.updates,
            calls: message.calls,
            outcome,
        }
    }

    /// 同一 event_id 只有命令内容完全一致才算重放，否则是 id 冲突。
    pub(in crate::runtime) fn matches(&self, message: &ClientMessage) -> bool {
        self.revision == message.revision
            && self.kind == message.kind
            && self.target == message.target
            && self.payload == message.payload
            && self.updates == message.updates
            && self.calls == message.calls
    }
}
