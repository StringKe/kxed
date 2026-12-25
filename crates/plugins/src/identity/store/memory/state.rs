//! `MemoryIdentityStore` 内部并发状态容器与模拟故障开关。

use crate::identity::error::IdentityError;
use crate::identity::model::{
    AuthEventRecord, MembershipRecord, TenantInvitationRecord, TenantRecord, User, UserCredential,
    UserIdentity, UserMergeRecord, UserSession,
};
use parking_lot::RwLock;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Default)]
pub(super) struct MemoryState {
    pub(super) users: BTreeMap<i64, User>,
    pub(super) identities: BTreeMap<i64, UserIdentity>,
    pub(super) credentials: BTreeMap<i64, UserCredential>,
    pub(super) sessions: BTreeMap<i64, UserSession>,
    pub(super) auth_events: Vec<AuthEventRecord>,
    pub(super) merges: BTreeMap<i64, UserMergeRecord>,
    pub(super) tenants: BTreeMap<String, TenantRecord>,
    pub(super) memberships: BTreeMap<i64, MembershipRecord>,
    pub(super) invitations: BTreeMap<i64, TenantInvitationRecord>,
}

/// 内存身份存储实现；支持模拟存储故障（`set_unavailable`）用于 `auth_outage` 503 回归验证。
#[derive(Clone, Default)]
pub struct MemoryIdentityStore {
    state: Arc<RwLock<MemoryState>>,
    unavailable: Arc<AtomicBool>,
}

impl MemoryIdentityStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// 测试辅助：切换模拟存储故障状态（开启后所有读写返回 `AuthenticationUnavailable` 503）。
    pub fn set_unavailable(&self, unavailable: bool) {
        self.unavailable.store(unavailable, Ordering::Release);
    }

    pub(super) fn check_available(&self) -> Result<(), IdentityError> {
        if self.unavailable.load(Ordering::Acquire) {
            return Err(IdentityError::unavailable(
                "memory store marked unavailable",
            ));
        }
        Ok(())
    }

    pub(super) fn read_state(
        &self,
    ) -> Result<parking_lot::RwLockReadGuard<'_, MemoryState>, IdentityError> {
        self.check_available()?;
        Ok(self.state.read())
    }

    pub(super) fn write_state(
        &self,
    ) -> Result<parking_lot::RwLockWriteGuard<'_, MemoryState>, IdentityError> {
        self.check_available()?;
        Ok(self.state.write())
    }
}
