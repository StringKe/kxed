use crate::auth::ctx::ProcessTwoFactor;
use crate::auth::AuthGuard;
use crate::security::{RateLimiter, SecurityPlugin};
use kxed_core::plugin::{PluginResult, PluginRun, ProcessLocalProbe};
use kxed_core::{GuardName, ProcessLocalSurface, ProcessLocalUse, ProcessTopology};
use std::collections::BTreeMap;

/// 汇总进程本地状态面：持有进程内认证存储的 guard 上报 `auth` 面；默认 guard 持有存储且未注册 `SecurityPlugin` 时上报 `rate_limit` 面。
pub(super) fn process_local_uses(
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
    let issues_tokens = declared
        .get(default)
        .is_some_and(|guard| guard.store.is_some());
    if issues_tokens && !probe.is_registered::<SecurityPlugin>() {
        uses.push(ProcessLocalUse::new(
            ProcessLocalSurface::RateLimit,
            format!("{TWO_FACTOR_COUNTS} {TWO_FACTOR_REMEDY}"),
        ));
    }
    Ok(uses)
}

/// 未注册 `SecurityPlugin` 时挂载进程内限流器；运行期动态加入集群时输出告警。
pub(super) fn provide_two_factor_counter(
    ctx: &PluginRun,
    probe: &ProcessLocalProbe,
    process_local: &[ProcessLocalUse],
    topology: Option<&ProcessTopology>,
) -> PluginResult {
    if probe.is_registered::<SecurityPlugin>() {
        return Ok(());
    }
    ctx.provide(ProcessTwoFactor(RateLimiter::process_local()))?;
    let counted_here = process_local
        .iter()
        .any(|used| used.surface == ProcessLocalSurface::RateLimit);
    if let Some(topology) = topology.filter(|_| counted_here) {
        if !topology.acknowledges_process_local(ProcessLocalSurface::RateLimit) {
            topology.when_clustered(|| {
                tracing::warn!(
                    "auth: this process joined a cluster but {TWO_FACTOR_COUNTS} {TWO_FACTOR_REMEDY}"
                );
            });
        }
    }
    Ok(())
}

pub(super) fn process_local_use(guard: &GuardName) -> ProcessLocalUse {
    ProcessLocalUse::new(
        ProcessLocalSurface::Auth,
        format!(
            "guard {guard} keeps authentication records in process memory (MemoryAuthStore or an in-memory \
             SQLite database); a token issued here is not recognized by other processes and a revocation does \
             not reach them. {REMEDY}"
        ),
    )
}

pub(super) fn warn_when_clustered(topology: &ProcessTopology, guard: &GuardName) {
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

const REMEDY: &str = "Use RedisAuthStore on a shared Redis or Valkey instance (kxed feature `auth-redis` \
     or `cluster-backends`), or SqlAuthStore on a shared PostgreSQL, MySQL or TiDB database (kxed feature \
     `auth-postgres` or `auth-mysql`), or set `fabric.allow_process_local = [\"auth\"]` to record that \
     per-process authentication records are intended.";

const TWO_FACTOR_COUNTS: &str = "without SecurityPlugin the failure counts of account-table login, custom auth rate limiting, JSON \
     two-factor login, TOTP setup and recent authentication (ctx.accounts(), ctx.auth_rate_limiter(), ctx.two_factor_login(), ctx.totp_setup(..), \
     ctx.recent_auth()) are kept in process memory, so each process allows LOGIN_QUOTA, ACCOUNT_LOGIN_QUOTA, \
     TWO_FACTOR_QUOTA and RECENT_AUTH_QUOTA on its own.";

const TWO_FACTOR_REMEDY: &str = "Register SecurityPlugin with security.rate_limit.backend = \"redis\" \
     (kxed feature `security-redis`), or set `fabric.allow_process_local = [\"rate_limit\"]` if these entries \
     are not used or per-process counts are intended.";
