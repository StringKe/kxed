use crate::ctx::ProcessSecondFactors;
use crate::AuthGuard;
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{GuardName, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use kxed_plugin_security::{RateLimiter, SecurityPlugin};
use std::collections::BTreeMap;

/// 每个持有进程内认证存储的 guard 报一个 `auth` 面；缺省 guard 能做 JSON 两步登录而没注册 `SecurityPlugin` 时另报 `rate_limit` 面。
pub(crate) fn process_local_uses(
    declared: &BTreeMap<GuardName, &AuthGuard>,
    default: &GuardName,
    probe: &ProcessLocalProbe,
) -> PluginResult<Vec<ProcessLocalUse>> {
    let mut uses = Vec::new();
    for (name, guard) in declared {
        if let Some((store, _)) = &guard.store {
            if store.is_process_local(probe)? {
                uses.push(process_local_use(name));
            }
        }
    }
    // `ctx.two_factor_login()` 只给有认证存储的缺省 guard 签发 token。
    let issues_tokens = declared
        .get(default)
        .is_some_and(|guard| guard.store.is_some());
    if issues_tokens && !probe.registered::<SecurityPlugin>() {
        uses.push(ProcessLocalUse::new(
            ProcessLocalSurface::RateLimit,
            format!("{SECOND_FACTORS} {SECOND_FACTOR_REMEDY}"),
        ));
    }
    Ok(uses)
}

/// 没注册 `SecurityPlugin` 时把第二步失败计数挂在本 App 上；启动时已在集群里的拒绝由预检先行判定，运行期才加入只写 warn。
pub(crate) fn provide_second_factor_counter(
    ctx: &PluginRun,
    probe: &ProcessLocalProbe,
    process_local: &[ProcessLocalUse],
    topology: Option<&ProcessTopology>,
) -> PluginResult {
    if probe.registered::<SecurityPlugin>() {
        return Ok(());
    }
    ctx.provide(ProcessSecondFactors(RateLimiter::process_local()))?;
    let counted_here = process_local
        .iter()
        .any(|used| used.surface == ProcessLocalSurface::RateLimit);
    if let Some(topology) = topology.filter(|_| counted_here) {
        if !topology.acknowledges_process_local(ProcessLocalSurface::RateLimit) {
            topology.when_clustered(|| {
                tracing::warn!(
                    "auth: this process joined a cluster but {SECOND_FACTORS} {SECOND_FACTOR_REMEDY}"
                );
            });
        }
    }
    Ok(())
}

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

const SECOND_FACTORS: &str = "without SecurityPlugin the failure counts of account-table login, JSON \
     two-factor login, TOTP setup and password confirmation (ctx.accounts(), ctx.two_factor_login(), ctx.totp_setup(..), \
     ctx.recent_auth()) are kept in process memory, so each process allows LOGIN_QUOTA, ACCOUNT_LOGIN_QUOTA, \
     SECOND_FACTOR_QUOTA and PASSWORD_CONFIRMATION_QUOTA on its own.";

const SECOND_FACTOR_REMEDY: &str = "Register SecurityPlugin with security.rate_limit.backend = \"redis\" \
     (kxed feature `security-redis`), or set `fabric.allow_process_local = [\"rate_limit\"]` if these entries \
     are not used or per-process counts are intended.";
