use super::PeerSession;

impl PeerSession {
    pub(crate) fn set_route_token(&self, token: u64) {
        assert!(
            self.route_token.set(token).is_ok(),
            "session route token set twice"
        );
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
