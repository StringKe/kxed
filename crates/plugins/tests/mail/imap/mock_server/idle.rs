use super::MockState;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::sync::Notify;

/// 新邮件在一轮 `IDLE` 的哪个时刻被推送。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdlePushPoint {
    BeforeContinuation,
    BeforeDoneOk,
}

#[derive(Default)]
pub(super) struct IdleSignals {
    pub(super) mailbox_changed: Notify,
    pub(super) listening: Notify,
}

pub(super) async fn handle_idle<S: AsyncRead + AsyncWrite + Unpin>(
    reader: &mut BufReader<S>,
    tag: &str,
    state: &Arc<Mutex<MockState>>,
    selected: Option<&str>,
    signals: &IdleSignals,
) -> std::io::Result<()> {
    let changed = signals.mailbox_changed.notified();
    tokio::pin!(changed);
    changed.as_mut().enable();
    let early = scripted_push(state, selected, IdlePushPoint::BeforeContinuation);
    send(reader, &format!("{early}+ idling\r\n")).await?;
    signals.listening.notify_one();
    let mut line = String::new();
    loop {
        tokio::select! {
            () = &mut changed => {
                changed.set(signals.mailbox_changed.notified());
                changed.as_mut().enable();
                let exists = exists_line(state, selected);
                send(reader, &exists).await?;
            }
            read = reader.read_line(&mut line) => {
                if read? == 0 || line.trim().eq_ignore_ascii_case("DONE") {
                    let late = scripted_push(state, selected, IdlePushPoint::BeforeDoneOk);
                    return send(reader, &format!("{late}{tag} OK IDLE terminated\r\n")).await;
                }
                line.clear();
            }
        }
    }
}

async fn send<S: AsyncRead + AsyncWrite + Unpin>(
    reader: &mut BufReader<S>,
    text: &str,
) -> std::io::Result<()> {
    reader.get_mut().write_all(text.as_bytes()).await?;
    reader.get_mut().flush().await
}

fn exists_line(state: &Mutex<MockState>, selected: Option<&str>) -> String {
    let st = state.lock().unwrap();
    let count = selected
        .and_then(|name| st.mailboxes.get(name))
        .map_or(0, |folder| folder.messages.len());
    format!("* {count} EXISTS\r\n")
}

fn scripted_push(state: &Mutex<MockState>, selected: Option<&str>, at: IdlePushPoint) -> String {
    {
        let mut st = state.lock().unwrap();
        let Some((_, raw)) = st.scripted_push.take_if(|(point, _)| *point == at) else {
            return String::new();
        };
        if let Some(folder) = selected.and_then(|name| st.mailboxes.get_mut(name)) {
            folder.push(raw, &[]);
        }
    }
    exists_line(state, selected)
}
