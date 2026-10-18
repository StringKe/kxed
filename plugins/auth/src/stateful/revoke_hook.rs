use super::{AuthSessions, RevokeScope};
use kxed_core::plugin::AppState;
use kxed_core::{CloseReason, ConnectionControlHandle, GuardName, Uid};

impl AuthSessions {
    pub(crate) fn with_connections(mut self, state: AppState) -> Self {
        self.connections = RevokeHook::new(state, self.guard().clone());
        self
    }
}

/// 撤销一个 subject 的全部认证记录后，断开绑定到该 guard 下 `Uid::of(guard, subject)` 的连接：只靠 `recv` 收发、不做身份检查的
/// WebSocket 也随之关闭，另一个 guard 的同名 subject 不受影响。按会话、设备或「除当前外」撤销分不出是哪条连接，仍靠复查生效。
#[derive(Clone, Default)]
pub(crate) struct RevokeHook(Option<(AppState, GuardName)>);

impl RevokeHook {
    pub(crate) fn new(state: AppState, guard: GuardName) -> Self {
        Self(Some((state, guard)))
    }

    pub(crate) fn after_revoke(&self, subject: &str, scope: &RevokeScope) {
        if !matches!(scope, RevokeScope::All) {
            return;
        }
        let Some((state, guard)) = &self.0 else {
            return;
        };
        let Some(control) = state.get::<ConnectionControlHandle>() else {
            return;
        };
        match control.disconnect_user(Uid::of(guard, subject), CloseReason::Unauthorized) {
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
    use kxed_core::{ConnectionControl, Reject};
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

    fn guard(name: &str) -> GuardName {
        GuardName::new(name).unwrap()
    }

    fn hooked(name: &str) -> (RevokeHook, Arc<Recorder>) {
        let recorder = Arc::new(Recorder::default());
        let control: Arc<dyn ConnectionControl> = recorder.clone();
        let state = AppState::with_framework_state(ConnectionControlHandle::new(control)).unwrap();
        (RevokeHook::new(state, guard(name)), recorder)
    }

    #[test]
    fn revoking_every_record_of_a_subject_disconnects_only_that_guards_uid() {
        let (hook, recorder) = hooked("staff");
        hook.after_revoke("7", &RevokeScope::All);
        assert_eq!(
            recorder.calls(),
            vec![(Uid::of(&guard("staff"), "7"), CloseReason::Unauthorized)]
        );
        assert_ne!(recorder.calls()[0].0, Uid::of(&guard("user"), "7"));
    }

    #[test]
    fn narrower_scopes_and_unhooked_guards_disconnect_nothing() {
        let (hook, recorder) = hooked("user");
        hook.after_revoke("7", &RevokeScope::Session("s1".to_owned()));
        hook.after_revoke("7", &RevokeScope::Device("phone".to_owned()));
        hook.after_revoke("7", &RevokeScope::Except("s1".to_owned()));
        RevokeHook::default().after_revoke("7", &RevokeScope::All);
        assert!(recorder.calls().is_empty());
        RevokeHook::new(AppState::default(), guard("user")).after_revoke("7", &RevokeScope::All);
    }
}
