use kxed_core::plugin::PluginError;
use kxed_core::{GuardName, ProcessLocalSurface, ProcessTopology};

/// 进程内认证记录在 N>1 下让别的进程认不出本进程签发的 token，撤销也只在本进程生效。
/// 启动时已在集群里就拒绝启动；运行期才被远端加入只写 warn，不关掉正在运行的进程。
pub(crate) fn check(topology: &ProcessTopology, guard: &GuardName) -> Result<(), PluginError> {
    if !topology.allows_process_local(ProcessLocalSurface::Auth) {
        return Err(PluginError::message(format!(
            "auth: this process starts as part of a cluster but guard {guard} keeps authentication records in \
             process memory (MemoryAuthStore or an in-memory SQLite database); a token issued here is not \
             recognized by other processes and a revocation does not reach them. {REMEDY}"
        )));
    }
    if !topology.acknowledges_process_local(ProcessLocalSurface::Auth) {
        let guard = guard.clone();
        topology.when_clustered(move || {
            tracing::warn!(
                "auth: this process joined a cluster but guard {guard} keeps authentication records in process \
                 memory; a token issued here is not recognized by other processes and a revocation does not \
                 reach them. {REMEDY}"
            );
        });
    }
    Ok(())
}

const REMEDY: &str = "Use SqlAuthStore on a shared PostgreSQL, MySQL or TiDB database (kxed feature `auth-postgres` \
     or `auth-mysql`), or set `fabric.allow_process_local = [\"auth\"]` to record that per-process \
     authentication records are intended.";
