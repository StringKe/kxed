use super::ActorArgs;
use crate::resident::ownership::OwnershipGuard;
use crate::resident::table::{ResidentKey, ResidentTable};
use std::sync::Arc;

pub(super) struct ActorCleanup {
    table: Arc<ResidentTable>,
    key: ResidentKey,
    digest: [u8; 16],
    fence: u64,
    ownership: Arc<OwnershipGuard>,
}

impl ActorCleanup {
    pub(super) fn new(args: &ActorArgs) -> Self {
        Self {
            table: args.table.clone(),
            key: args.key.clone(),
            digest: args.digest,
            fence: args.fence,
            ownership: args.ownership.clone(),
        }
    }
}

impl Drop for ActorCleanup {
    fn drop(&mut self) {
        // guard 在 spawn 前构造，actor 从未被 poll 就被取消时也须撤销归属并归还容量。
        self.ownership.revoke();
        self.table
            .remove_if_fence_matches(&self.key, &self.digest, self.fence);
    }
}
