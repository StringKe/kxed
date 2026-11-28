mod custom;
mod default;
#[cfg(test)]
mod tests;

use super::TcpEncoder;
use crate::outbound::{ClientFrameReceiver, QueuedClientFrame};
use crate::protocol::accept::{write_before_deadline, IDLE_LIVENESS_CHECK};
use crate::protocol::tls::tcp_io::TcpWriteHalf;
use crate::AppErr;
use kxed_runtime::fabric::Reject;
use std::future::Future;
use tokio::sync::watch;

/// 交回 write half：写端正常 shutdown 后 owner 还要把它与 read half 合回，读掉对端的在途数据再关闭。
/// `encoder` 为 `None` 是默认分帧，走批量写的快速路径。
pub(super) async fn tcp_writer<W: TcpWriteHalf>(
    mut write: W,
    mut receiver: ClientFrameReceiver,
    termination: watch::Receiver<bool>,
    encoder: Option<Box<dyn TcpEncoder>>,
    max_frame_len: usize,
) -> (W, std::result::Result<(), AppErr>) {
    let result = match encoder {
        None => {
            default::default_tcp_writer(&mut write, receiver, termination, |write: &&mut W| {
                write.peer_failed()
            })
            .await
        }
        Some(encoder) => {
            custom::custom_and_shutdown(
                &mut write,
                &mut receiver,
                termination,
                encoder,
                max_frame_len,
            )
            .await
        }
    };
    (write, result)
}

/// 写超时已由 `write_before_deadline` 记 WARN；其余写失败来自对端停止读取、RST 或断开，属于对端问题，不走 `From<io::Error>`（那条转换按 handler 内部错误记 ERROR）。
async fn bounded_write<T>(
    write: impl Future<Output = std::io::Result<T>>,
) -> std::result::Result<T, AppErr> {
    match write_before_deadline(write, "tcp").await {
        Some(Ok(written)) => Ok(written),
        Some(Err(error)) => {
            tracing::debug!(
                category = "io",
                status = "failed",
                handler = "writer",
                protocol = "tcp",
                lifecycle = "write",
                kind = ?error.kind(),
                "peer stopped accepting output"
            );
            Err(AppErr::from(Reject::PeerDead))
        }
        None => Err(AppErr::from(Reject::PeerDead)),
    }
}

/// 空闲到期且对端已失败时返回 `Departed`，writer 结束并由 owner 终止连接。
enum Idle<T> {
    Frame(T),
    Closed,
    Departed,
}

async fn next_frame<W>(
    receiver: &mut ClientFrameReceiver,
    termination: &mut watch::Receiver<bool>,
    write: &W,
    failed: &impl Fn(&W) -> bool,
) -> Idle<QueuedClientFrame> {
    loop {
        match tokio::time::timeout(IDLE_LIVENESS_CHECK, receiver.recv_or_terminate(termination))
            .await
        {
            Ok(Some(frame)) => return Idle::Frame(frame),
            Ok(None) => return Idle::Closed,
            Err(_) if failed(write) => return Idle::Departed,
            Err(_) => {}
        }
    }
}

pub(super) fn log_tcp_writer_result(result: std::result::Result<(), AppErr>) {
    match result {
        Ok(()) => {}
        Err(error) => tracing::debug!(
            category = "app_error",
            status = error.status().as_u16(),
            handler = "writer",
            protocol = "tcp",
            lifecycle = "stopped",
            "protocol writer stopped"
        ),
    }
}
