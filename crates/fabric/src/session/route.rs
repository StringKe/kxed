use super::*;

impl Session {
    pub(crate) fn set_route_tracking(&self, token: u64, hook: SessionCloseHook) {
        assert!(
            self.route_token.set(token).is_ok(),
            "session route token set twice"
        );
        assert!(
            self.close_hook.set(hook).is_ok(),
            "session close hook set twice"
        );
        if self.is_closed() {
            (self.close_hook.get().expect("session close hook"))(self.peer, self.generation, token);
        }
    }

    /// 结算归属键。session 还没被 install 时为 None：此时没有任何 ask/ack
    /// 能以它为 owner 登记，入站结算一律丢弃。
    pub(crate) fn settle_route(&self) -> Option<u64> {
        self.route_token.get().copied()
    }

    pub(crate) fn route_token(&self) -> u64 {
        *self
            .route_token
            .get()
            .expect("installed session route token")
    }
}
