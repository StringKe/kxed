//! 认证记录的运维命令：按 subject 查看与撤销 token 和 session，清理过期记录。

use crate::{AuthGuards, AuthPlugin, AuthSessionInfo, AuthSessions, RevokeScope};
use kxed_core::command::{Cell, Command, Output, Record, Table};
use kxed_core::{AppCtx, AppErr, StatusCode};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

kxed_core::command_group!("auth", "Inspect and revoke tokens and sessions");

#[derive(Command)]
#[command(
    name = "auth sessions",
    plugin = AuthPlugin,
    about = "List the tokens and sessions of a subject that are still valid"
)]
struct AuthSessionsList {
    #[arg(help = "Authentication subject, the account id")]
    subject: String,
    #[arg(long, help = "Guard name; defaults to auth.default_guard")]
    guard: Option<String>,
}

impl Command for AuthSessionsList {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let sessions = guard_sessions(ctx, self.guard.as_deref())?;
        let mut table = Table::new([
            "id",
            "kind",
            "device",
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

fn session_row(info: AuthSessionInfo) -> [Cell; 8] {
    [
        info.id.into(),
        info.kind.scheme().into(),
        info.device.into(),
        Cell::opt(info.tenant),
        info.abilities.into(),
        at(info.created_at).into(),
        at(info.last_seen_at).into(),
        at(info.expires_at).into(),
    ]
}

#[derive(Command)]
#[command(
    name = "auth revoke",
    destructive,
    plugin = AuthPlugin,
    about = "Revoke the tokens and sessions of a subject; without a scope, revoke all of them"
)]
struct AuthRevoke {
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
}

impl Command for AuthRevoke {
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
        let revoked = sessions.revoke(&self.subject, scope).await?;
        Ok(Record::new().field("revoked", revoked).into())
    }
}

#[derive(Command)]
#[command(
    name = "auth prune",
    plugin = AuthPlugin,
    about = "Delete records that expired or whose revocation retention has passed, at most --limit per run"
)]
struct AuthPrune {
    #[arg(long, default = 1000, range = 1..=10000, help = "Most records to delete in this run")]
    limit: usize,
    #[arg(long, help = "Guard name; defaults to auth.default_guard")]
    guard: Option<String>,
}

impl Command for AuthPrune {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let sessions = guard_sessions(ctx, self.guard.as_deref())?;
        let pruned = sessions.prune(self.limit).await?;
        Ok(Record::new().field("pruned", pruned).into())
    }
}

/// 进程内存里的记录只属于持有它的进程，命令进程读写的是自己那份空存储。
fn guard_sessions(ctx: &AppCtx, guard: Option<&str>) -> Result<Arc<AuthSessions>, AppErr> {
    let guards = ctx
        .state::<AuthGuards>()
        .ok_or_else(|| AppErr::unprocessable("AuthPlugin has not published AuthGuards"))?;
    let name = guard.unwrap_or_else(|| guards.default_guard().as_str());
    let Some(sessions) = guards.get(name) else {
        let message = if guards.is_declared(name) {
            format!("authentication guard {name} has no AuthStore; declare it with with_store(..) or with_database(..)")
        } else {
            format!("authentication guard {name} is not declared")
        };
        return Err(AppErr::unprocessable(message));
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
