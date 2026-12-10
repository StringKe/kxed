//! 按收件人寻址的会话通知：收件人是登录身份（guard 与 subject），不是浏览器的 session token，Task、订阅者与命令手里都有它。
//! 每个进程只写自己持有的会话，N>1 由宿主扇出到其余进程。

use super::super::session::SessionNotification;
use super::super::{opaque_token, LivecellRuntime, RuntimeError, RuntimeInner};
use crate::{LiveNotice, NotificationRecord, Viewer};

/// level 与 message 的合计上限：N>1 时整条通知内联进一帧 relay tell。
const MAX_NOTIFICATION_BYTES: usize = 32 * 1024;

impl LivecellRuntime {
    /// 推给与 `to` 同一 guard、同一 subject 的全部会话，tenant 与认证会话不参与匹配，返回本进程写入的会话数；N>1 时经集群扇出到其余节点各自写入，不计入、丢失不补发。
    /// kxed 应用写 `ctx.livecell()?.notify(uid, notice)`，这里是不经 kxed 宿主时的入口。
    /// `to` 未登录时返回 `InvalidNotification`，level 与 message 合计超过 32 KiB 时返回 `ResourceLimit`。
    pub async fn notify_viewer(
        &self,
        to: &Viewer,
        notice: impl Into<LiveNotice>,
    ) -> Result<usize, RuntimeError> {
        let notice = notice.into();
        let (level, message) = (notice.level(), notice.message());
        check_notification(to, level, message)?;
        let written = self.notify_held(to, level, message)?;
        self.inner.relay_notify(to, level, message);
        Ok(written)
    }

    /// 宿主把对端节点扇出来的通知交给本机：只写本机会话，不继续扇出。
    #[doc(hidden)]
    pub fn notify_relayed(
        &self,
        to: &Viewer,
        level: &str,
        message: &str,
    ) -> Result<usize, RuntimeError> {
        check_notification(to, level, message)?;
        self.notify_held(to, level, message)
    }

    /// 已写入的会话不能因为别的会话失败而整体报错，否则调用方重发会让它们多出一条；全部失败才返回错误。
    fn notify_held(&self, to: &Viewer, level: &str, message: &str) -> Result<usize, RuntimeError> {
        let mut written = 0;
        let mut failure = None;
        for session in self.inner.sessions_of(to) {
            match self.notify_session(&session, level, message) {
                Ok(_) => written += 1,
                Err(RuntimeError::SessionNotFound) => {}
                Err(error) => {
                    failure.get_or_insert(error);
                }
            }
        }
        match failure {
            Some(error) if written == 0 => Err(error),
            Some(error) => {
                tracing::warn!(target: "kxed::livecell", error = %error, written, "livecell notification was not written to every session of the recipient");
                Ok(written)
            }
            None => Ok(written),
        }
    }

    /// 写进一个本进程持有的会话，推给它此刻在线的 page。
    pub(crate) fn notify_session(
        &self,
        session: &str,
        level: impl Into<String>,
        message: impl Into<String>,
    ) -> Result<NotificationRecord, RuntimeError> {
        let notification = NotificationRecord {
            id: opaque_token().map_err(|_| RuntimeError::Entropy)?,
            level: level.into(),
            message: message.into(),
            read: false,
        };
        self.inner.notification_transaction(session, |next| {
            let visible_pages = self.inner.visible_pages(session)?;
            next.push_back(SessionNotification {
                notification: notification.clone(),
                visible_pages: visible_pages.clone(),
            });
            while next.len() > self.inner.config.max_notifications_per_session {
                next.pop_front();
            }
            let (pushes, failure) =
                self.inner
                    .page_pushes(session, next, visible_pages.into_iter())?;
            if pushes.is_empty() {
                if let Some(error) = failure {
                    return Err(error);
                }
            }
            Ok(((), pushes))
        })?;
        Ok(notification)
    }
}

impl RuntimeInner {
    pub(in crate::runtime) fn sessions_of(&self, to: &Viewer) -> Vec<String> {
        self.sessions
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .of(to)
    }
}

fn check_notification(to: &Viewer, level: &str, message: &str) -> Result<(), RuntimeError> {
    if !to.is_authenticated() {
        return Err(RuntimeError::InvalidNotification);
    }
    if level.len() + message.len() > MAX_NOTIFICATION_BYTES {
        return Err(RuntimeError::ResourceLimit {
            resource: "notification bytes",
            limit: MAX_NOTIFICATION_BYTES,
        });
    }
    Ok(())
}
