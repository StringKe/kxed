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

    pub(crate) fn route_token(&self) -> u64 {
        *self
            .route_token
            .get()
            .expect("installed session route token")
    }
}
