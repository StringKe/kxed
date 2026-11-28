//! session 存储的运维命令。

use crate::session::{SessionPlugin, SessionReader, SessionStoreLocality, SessionStoreScope};
use kxed_core::command::{Cell, Command, Output, Record};
use kxed_core::{AppCtx, AppErr, StatusCode};

kxed_core::command_group!("session", "Inspect the session store");

#[derive(Command)]
#[command(
    name = "session stat",
    owners = [SessionPlugin],
    about = "Show the session backend and how many unexpired sessions it holds",
    long_about = "The Redis backend SCANs every session key, which takes a while on a large keyspace."
)]
struct SessionStat {}

impl Command for SessionStat {
    async fn run(self, ctx: &AppCtx) -> Result<Output, AppErr> {
        let missing = || {
            AppErr::unprocessable("SessionPlugin has not published its store")
                .with_code("session_store_not_registered")
        };
        let scope = ctx.state::<SessionStoreScope>().ok_or_else(missing)?;
        if scope.locality() == SessionStoreLocality::ProcessLocal {
            return Err(AppErr::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "the session store is process-local (the memory backend or an in-memory SQLite database); a command process cannot see the serving process's sessions",
            ));
        }
        let store = ctx.state::<SessionReader>().ok_or_else(missing)?;
        let sessions = store
            .count()
            .await
            .map_err(|error| AppErr::new(StatusCode::SERVICE_UNAVAILABLE, error))?;
        Ok(Record::new()
            .field("backend", store.backend())
            .field("sessions", Cell::opt(sessions))
            .into())
    }
}
