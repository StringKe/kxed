use super::{AuthSessions, RevokeScope};
use kxed_core::plugin::AppState;
use kxed_core::{CloseReason, ConnectionControlHandle};

impl AuthSessions {
    pub(crate) fn with_connections(mut self, state: AppState) -> Self {
        self.connections = RevokeHook::new(state);
        self
    }
}

/// 撤销一个 subject 的全部认证记录后，断开绑定到同名 uid 的连接：只靠 `recv` 收发、不做身份检查的 WebSocket 也随之关闭。
/// 只挂在 primary guard 上，uid 按教程的写法取该 guard 的 subject；按会话、设备或「除当前外」撤销分不出是哪条连接，仍靠复查生效。
#[derive(Clone, Default)]
pub(crate) struct RevokeHook(Option<AppState>);

impl RevokeHook {
    pub(crate) fn new(state: AppState) -> Self {
        Self(Some(state))
    }

    pub(crate) fn after_revoke(&self, subject: &str, scope: &RevokeScope) {
        if !matches!(scope, RevokeScope::All) {
            return;
        }
        let Some(control) = self
            .0
            .as_ref()
            .and_then(AppState::get::<ConnectionControlHandle>)
        else {
            return;
        };
        match control.disconnect_user(subject, CloseReason::Unauthorized) {
            Ok(closed) => tracing::debug!(closed, "revoked subject's local connections closed"),
            // 认证记录已经撤销，下一次身份复查照样拒绝；断开失败只影响不复查的连接，记 warn 不回滚撤销。
            Err(reject) => {
                tracing::warn!(?reject, "revoked subject's connections were not all closed")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kxed_core::{ConnectionControl, Reject, Uid};
    use std::sync::{Arc, Mutex};

    #[derive(Default)]
    struct Recorder(Mutex<Vec<(Uid, CloseReason)>>);

    impl Recorder {
        fn calls(&self) -> Vec<(Uid, CloseReason)> {
            self.0.lock().unwrap().clone()
        }
    }

    impl ConnectionControl for Recorder {
        fn disconnect_user(&self, uid: &Uid, reason: CloseReason) -> Result<usize, Reject> {
            self.0.lock().unwrap().push((uid.clone(), reason));
            Ok(1)
        }
    }

    fn hooked() -> (RevokeHook, Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let control: Arc<dyn ConnectionControl> = recorder.clone();
        let state = AppState::with_framework_state(ConnectionControlHandle::new(control)).unwrap();
        (RevokeHook::new(state), recorder)
    }

    #[test]
    fn revoking_every_record_of_a_subject_disconnects_its_uid() {
        let (hook, recorder) = hooked();
        hook.after_revoke("7", &RevokeScope::All);
        assert_eq!(
            recorder.calls(),
            vec![(Uid::from("7"), CloseReason::Unauthorized)]
        );
    }

    #[test]
    fn narrower_scopes_and_unhooked_guards_disconnect_nothing() {
        let (hook, recorder) = hooked();
        hook.after_revoke("7", &RevokeScope::Session("s1".to_owned()));
        hook.after_revoke("7", &RevokeScope::Device("phone".to_owned()));
        hook.after_revoke("7", &RevokeScope::Except("s1".to_owned()));
        RevokeHook::default().after_revoke("7", &RevokeScope::All);
        assert!(recorder.calls().is_empty());
        RevokeHook::new(AppState::default()).after_revoke("7", &RevokeScope::All);
    }
}
