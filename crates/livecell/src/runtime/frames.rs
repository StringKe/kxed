//! `EventCtx::append_html` 在事件中途推给本页的帧。宿主在命令执行期间把帧写给浏览器，命令结束后先写完剩余的帧再写回执，帧因此总早于回执到达。

use super::dispatch::EncodedResponse;
use super::{outbound, RuntimeInner};
use crate::{Effect, ServerMessage, PROTOCOL_VERSION};
use std::sync::Arc;
use tokio::sync::mpsc::UnboundedSender;

/// 一个事件（含同一条消息里的全部操作）至多单独送出的帧数，之后的片段随回执送达。
pub(crate) const MAX_APPEND_FRAMES: usize = 256;

pub(crate) struct FrameSink {
    sender: UnboundedSender<EncodedResponse>,
    inner: Arc<RuntimeInner>,
    page: String,
    revision: u64,
    sent: usize,
    bytes: usize,
}

impl FrameSink {
    pub(super) fn new(
        sender: UnboundedSender<EncodedResponse>,
        inner: Arc<RuntimeInner>,
        page: String,
        revision: u64,
    ) -> Self {
        Self {
            sender,
            inner,
            page,
            revision,
            sent: 0,
            bytes: 0,
        }
    }

    /// 帧数用完、超出限额或连接已关闭时交还片段，由调用方并进回执；在途帧合计不超过一条响应的字节上限。
    pub(crate) fn send(
        &mut self,
        target: String,
        html: String,
        view_assets: kxed_view::Assets,
    ) -> Result<(), (String, String, kxed_view::Assets)> {
        if self.sent >= MAX_APPEND_FRAMES || self.sender.is_closed() {
            return Err((target, html, view_assets));
        }
        let response = ServerMessage {
            version: PROTOCOL_VERSION,
            page: self.page.clone(),
            connection: None,
            csrf: None,
            event_id: None,
            revision: self.revision,
            returns: Vec::new(),
            dispatches: Vec::new(),
            error: None,
            assets: crate::asset::view_assets_to_descriptors(&view_assets),
            effects: vec![Effect::Append {
                target: target.clone(),
                html: html.clone(),
            }],
        };
        let limits = &self.inner.config;
        let Ok(bytes) = outbound::encode_response(&response, limits) else {
            return Err((target, html, view_assets));
        };
        if self.bytes.saturating_add(bytes.len()) > limits.max_response_bytes {
            return Err((target, html, view_assets));
        }
        let frame = EncodedResponse {
            response: Arc::new(response),
            bytes,
        };
        let size = frame.bytes.len();
        if self.sender.send(frame).is_err() {
            return Err((target, html, view_assets));
        }
        self.sent += 1;
        self.bytes += size;
        Ok(())
    }
}
