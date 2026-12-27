use super::{MANIFEST, fuzz_metadata};
use crate::support::derived_lock::{self, Spec};
#[cfg(test)]
pub(super) use crate::support::derived_lock::{compat_class, drift};
use anyhow::Result;

const LOCK_SPEC: Spec = Spec {
    manifest: MANIFEST,
    lock_path: "fuzz/Cargo.lock",
    refresh_command: "cargo xtask fuzz lock",
};

/// 从根锁复制后让 cargo 只补 fuzz 独有的包并删掉未用条目，共有包沿用根锁版本。
pub(super) fn derive() -> Result<()> {
    derived_lock::derive(&LOCK_SPEC, fuzz_metadata)
}

pub(super) fn check() -> Result<()> {
    derived_lock::check(&LOCK_SPEC, fuzz_metadata)
}
