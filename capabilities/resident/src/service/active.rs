//! 进程级 `ACTIVE` Resident 运行期注册表；与 `capabilities/event` 的
//! `ACTIVE_EVENT` 同一模式，用 `Weak` 避免这份全局引用延长 service 生命期。

use super::ResidentService;
use crate::error::ResidentError;
use parking_lot::RwLock;
use std::sync::{Arc, LazyLock, Weak};

static ACTIVE_RESIDENT: LazyLock<RwLock<Weak<ResidentService>>> =
    LazyLock::new(|| RwLock::new(Weak::new()));

/// 把 `service` 安装为本进程的 `ACTIVE` Resident 运行期；已安装另一个实例
/// 时拒绝，与 `capabilities/event` 的 `install_active` 同一约束。
pub(crate) fn install_active(service: &Arc<ResidentService>) -> Result<(), &'static str> {
    let mut active = ACTIVE_RESIDENT.write();
    if let Some(current) = active.upgrade() {
        if Arc::ptr_eq(&current, service) {
            return Ok(());
        }
        return Err("another ResidentService is already installed in this process");
    }
    *active = Arc::downgrade(service);
    Ok(())
}

pub(crate) fn clear_active(service: &Arc<ResidentService>) {
    let mut active = ACTIVE_RESIDENT.write();
    let owns_slot = active
        .upgrade()
        .is_none_or(|current| Arc::ptr_eq(&current, service));
    if owns_slot {
        *active = Weak::new();
    }
}

pub(crate) fn active_service() -> Result<Arc<ResidentService>, ResidentError> {
    ACTIVE_RESIDENT
        .read()
        .upgrade()
        .ok_or(ResidentError::Closed)
}
