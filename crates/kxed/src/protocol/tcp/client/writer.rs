use tokio::sync::{mpsc, oneshot, watch};

use super::io_loop::{WriteCommand, WriteStatus};
use super::options::TcpClientError;

/// 供优雅退登钩子或单向控制帧使用的轻量写入面。
pub struct TcpSessionWriter<Req> {
    pub(super) write_tx: mpsc::Sender<WriteCommand<Req>>,
    pub(super) alive: watch::Receiver<bool>,
}

impl<Req> Clone for TcpSessionWriter<Req> {
    fn clone(&self) -> Self {
        Self {
            write_tx: self.write_tx.clone(),
            alive: self.alive.clone(),
        }
    }
}

impl<Req: Send + 'static> TcpSessionWriter<Req> {
    /// 发送单向帧（例如优雅退登或心跳）；写出完成才返回。
    pub async fn send(&self, request: Req) -> Result<(), TcpClientError> {
        if !*self.alive.borrow() {
            return Err(TcpClientError::Closed);
        }
        let (status_tx, status_rx) = oneshot::channel();
        self.write_tx
            .send(WriteCommand {
                request,
                status: status_tx,
                lifecycle: None,
            })
            .await
            .map_err(|_| TcpClientError::Closed)?;
        match status_rx.await {
            Ok(WriteStatus::Sent) => Ok(()),
            _ => Err(TcpClientError::Closed),
        }
    }
}
