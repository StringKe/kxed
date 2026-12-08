//! 认证记录的运维命令：按 subject 查看与撤销 token 和 session，清理过期记录；`with_accounts()` 的账户命令在 `accounts` 与 `totp`。

#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    unix
))]
mod accounts;
#[cfg(all(
    test,
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    unix
))]
mod tests;
#[cfg(all(
    any(feature = "auth-sql", all(feature = "auth", feature = "seaorm")),
    unix
))]
mod totp;

use crate::auth::{AuthConfig, AuthGuards, AuthPlugin, AuthSessionInfo, AuthSessions, RevokeScope};
use kxed_core::command::{usage_error, Cell, Command, Output, Record, Table, MAX_RUN_ROWS};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

kxed_core::command_group!("auth", "Inspect and revoke tokens and sessions");
kxed_core::command_group!("auth session", "List, revoke and prune tokens and sessions");

#[derive(Command)]
#[command(
    name = "auth session list",
    owners = [AuthPlugin],
    about = "List the tokens and sessions of a subject that are still valid"
)]
struct SessionList {
    #[arg(help = "Authentication subject, the account id")]
    subject: String,
    #[arg(long, help = "Guard name; defaults to auth.default_guard")]
    guard: Option<String>,
}

impl Command for SessionList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let sessions = guard_sessions(ctx, self.guard.as_deref())?;
        let mut table = Table::new([
            "id",
            "kind",
            "device",
            "ip",
            "user_agent",
            "tenant",
            "abilities",
            "created_at",
            "last_seen_at",
            "expires_at",
        ])
        .empty("No active sessions.");
        for info in sessions.sessions(&self.subject).await? {
            table.push(session_row(info));
        }
        Ok(table.into())
    }
}

fn session_row(info: AuthSessionInfo) -> [Cell; 10] {
    [
        info.id.into(),
        info.kind.scheme().into(),
        info.device.into(),
        Cell::opt(info.ip.map(|ip| ip.to_string())),
        Cell::opt(info.user_agent),
        Cell::opt(info.tenant),
        info.abilities.into(),
        at(info.created_at).into(),
        at(info.last_seen_at).into(),
        at(info.expires_at).into(),
    ]
}

#[derive(Command)]
#[command(
    name = "auth session revoke",
    destructive,
    owners = [AuthPlugin],
    about = "Revoke the tokens and sessions of a subject; without a scope, revoke all of them"
)]
struct SessionRevoke {
    #[arg(help = "Authentication subject, the account id")]
    subject: String,
    #[arg(
        long,
        conflicts_with = "device",
        conflicts_with = "except",
        help = "Only revoke this record"
    )]
    session: Option<String>,
    #[arg(
        long,
        conflicts_with = "except",
        help = "Only revoke the records of this device"
    )]
    device: Option<String>,
    #[arg(long, help = "Revoke every record except this one")]
    except: Option<String>,
    #[arg(long, help = "Guard name; defaults to auth.default_guard")]
    guard: Option<String>,
    #[arg(help = "Preview matching sessions without revoking any")]
    dry_run: bool,
}

impl Command for SessionRevoke {
    async fn check(&self, ctx: &AppCtx) -> Result<(), AppErr> {
        guard_sessions(ctx, self.guard.as_deref()).map(drop)
    }

    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let sessions = guard_sessions(ctx, self.guard.as_deref())?;
        let scope = match (self.session, self.device, self.except) {
            (Some(id), _, _) => RevokeScope::Session(id),
            (_, Some(device), _) => RevokeScope::Device(device),
            (_, _, Some(id)) => RevokeScope::Except(id),
            _ => RevokeScope::All,
        };
        if self.dry_run {
            let active = sessions.sessions(&self.subject).await?;
            let matched = count_matching_sessions(&active, &scope);
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_revoke")
                .field("guard", sessions.guard().as_str())
                .field("subject", self.subject)
                .field("scope", scope_label(&scope))
                .field("would_revoke", matched)
                .note("dry-run: no sessions were revoked")
                .into());
        }
        let revoked = sessions.revoke(&self.subject, scope).await?;
        Ok(Record::new().field("revoked", revoked).into())
    }
}

#[derive(Command)]
#[command(
    name = "auth session prune",
    owners = [AuthPlugin],
    about = "Delete records that expired or whose revocation retention has passed, at most 10000 per run",
    long_about = "When the run stops at 10000 records, the result says more, meaning more may remain; running the same command again deletes the next 10000."
)]
struct SessionPrune {
    #[arg(long, help = "Guard name; defaults to auth.default_guard")]
    guard: Option<String>,
    #[arg(help = "Preview the prune target and batch limits without deleting any records")]
    dry_run: bool,
}

impl Command for SessionPrune {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let sessions = guard_sessions(ctx, self.guard.as_deref())?;
        let config = ctx.config::<AuthConfig>()?;
        let batch = config.stateful_of(sessions.guard()).cleanup_batch_size;
        if self.dry_run {
            return Ok(Record::new()
                .field("dry_run", true)
                .field("action", "would_prune")
                .field("guard", sessions.guard().as_str())
                .field("batch_size", batch as u64)
                .field("max_rows", MAX_RUN_ROWS as u64)
                .note("dry-run: no expired or revoked sessions were deleted")
                .into());
        }
        Ok(pruned_outcome(prune_in_batches(&sessions, batch).await?).into())
    }
}

fn count_matching_sessions(active: &[AuthSessionInfo], scope: &RevokeScope) -> u64 {
    active
        .iter()
        .filter(|info| match scope {
            RevokeScope::All => true,
            RevokeScope::Session(id) => info.id == *id,
            RevokeScope::Device(device) => info.device == *device,
            RevokeScope::Except(id) => info.id != *id,
        })
        .count() as u64
}

fn scope_label(scope: &RevokeScope) -> &'static str {
    match scope {
        RevokeScope::All => "all",
        RevokeScope::Session(_) => "session",
        RevokeScope::Device(_) => "device",
        RevokeScope::Except(_) => "except",
    }
}

/// 每块一个事务、各自计 `operation_timeout`，与后台清理同一批量；某块不满说明已清完。
async fn prune_in_batches(sessions: &AuthSessions, batch: usize) -> Result<u64, AppErr> {
    let mut pruned = 0;
    while pruned < MAX_RUN_ROWS {
        let chunk = batch.min(MAX_RUN_ROWS - pruned);
        let deleted = sessions.prune(chunk).await?;
        pruned += chunk.min(deleted as usize);
        if deleted < chunk as u64 {
            break;
        }
    }
    Ok(pruned as u64)
}

/// store 的批量删除不报告剩余数，`more` 只表示停在上界、可能还有；刚好清完上界时重跑一次得到 0 条与 false。
pub(crate) fn pruned_outcome(pruned: u64) -> Record {
    let more = pruned >= MAX_RUN_ROWS as u64;
    let record = Record::new().field("pruned", pruned).field("more", more);
    if more {
        return record.note(format!(
            "stopped after {MAX_RUN_ROWS} records and more may remain; run the same command again to prune the rest"
        ));
    }
    record
}

/// 进程内存里的记录只属于持有它的进程，命令进程读写的是自己那份空存储。
const GUARDS_NOT_REGISTERED: &str = "auth_guards_not_registered";
const STORE_NOT_REGISTERED: &str = "auth_store_not_registered";

fn guard_sessions(ctx: &AppCtx, guard: Option<&str>) -> Result<Arc<AuthSessions>, AppErr> {
    let guards = ctx.state::<AuthGuards>().ok_or_else(|| {
        AppErr::unprocessable("AuthPlugin has not published AuthGuards")
            .with_code(GUARDS_NOT_REGISTERED)
    })?;
    let name = guard.unwrap_or_else(|| guards.default_guard().as_str());
    if !guards.is_declared(name) {
        let declared: Vec<&str> = guards
            .declared()
            .map(|declared| declared.as_str())
            .collect();
        return Err(usage_error(format!(
            "authentication guard {name} is not declared; declared: {}",
            declared.join(", ")
        )));
    }
    let Some(sessions) = guards.get(name) else {
        return Err(AppErr::unprocessable(format!("authentication guard {name} has no AuthStore; declare it with with_store(..) or with_database(..)")).with_code(STORE_NOT_REGISTERED));
    };
    if sessions.is_process_local() {
        return Err(AppErr::new(
            StatusCode::SERVICE_UNAVAILABLE,
            format!("authentication guard {name} keeps its records in process memory; a command process cannot see the serving process's records, use a shared AuthStore such as with_database(..)"),
        ));
    }
    Ok(sessions.clone())
}

fn at(seconds: i64) -> SystemTime {
    UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).unwrap_or_default())
}
