use kxed_core::{GuardName, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};

/// 进程内认证记录在 N>1 下让别的进程认不出本进程签发的 token，撤销也只在本进程生效。
pub(crate) fn process_local_use(guard: &GuardName) -> ProcessLocalUse {
    ProcessLocalUse::new(
        ProcessLocalSurface::Auth,
        format!(
            "guard {guard} keeps authentication records in process memory (MemoryAuthStore or an in-memory \
             SQLite database); a token issued here is not recognized by other processes and a revocation does \
             not reach them. {REMEDY}"
        ),
    )
}

/// 启动时已在集群里的拒绝由 [`ProcessTopology::check_process_local`] 先行判定；运行期才被远端加入只写 warn。
pub(crate) fn warn_when_clustered(topology: &ProcessTopology, guard: &GuardName) {
    if topology.acknowledges_process_local(ProcessLocalSurface::Auth) {
        return;
    }
    let guard = guard.clone();
    topology.when_clustered(move || {
        tracing::warn!(
            "auth: this process joined a cluster but guard {guard} keeps authentication records in process \
             memory; a token issued here is not recognized by other processes and a revocation does not \
             reach them. {REMEDY}"
        );
    });
}

const REMEDY: &str = "Use SqlAuthStore on a shared PostgreSQL, MySQL or TiDB database (kxed feature `auth-postgres` \
     or `auth-mysql`), or set `fabric.allow_process_local = [\"auth\"]` to record that per-process \
     authentication records are intended.";
