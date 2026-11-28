//! `resident list`：离线列出编进 binary 的 Resident 声明与各自处理的消息。

use crate::resident::{
    MessageHandlerRegistration, ResidentPlugin, ResidentRegistration, IDLE_TIMEOUT_UNSET,
};
use kxed_core::command::{Cell, Command, Output, Table};
use kxed_core::{AppCtx, AppErr};
use std::collections::BTreeMap;
use std::time::Duration;

kxed_core::command_group!("resident", "List Resident declarations");

#[derive(Command)]
#[command(
    name = "resident list",
    offline,
    owners = [ResidentPlugin],
    about = "List the Residents this binary declares with their messages and limits"
)]
struct ResidentList {}

impl Command for ResidentList {
    async fn run(self, _ctx: &AppCtx) -> Result<Output, AppErr> {
        let mut messages: BTreeMap<&str, Vec<String>> = BTreeMap::new();
        for handler in inventory::iter::<MessageHandlerRegistration> {
            messages
                .entry(handler.resident_name)
                .or_default()
                .push(handler.message.to_owned());
        }
        let mut registrations: Vec<&ResidentRegistration> = inventory::iter::<ResidentRegistration>
            .into_iter()
            .collect();
        registrations.sort_by_key(|registration| registration.name);
        let mut table = Table::new([
            "name",
            "messages",
            "idle_timeout",
            "max_call_bytes",
            "max_reply_bytes",
            "source",
        ])
        .empty("No residents are declared.");
        for registration in registrations {
            let mut handled = messages.remove(registration.name).unwrap_or_default();
            handled.sort();
            table.push([
                registration.name.into(),
                handled.into(),
                idle(registration.idle_timeout),
                registration.max_call_bytes.into(),
                registration.max_reply_bytes.into(),
                registration.type_path.into(),
            ]);
        }
        Ok(table.into())
    }
}

/// 省略 `idle` 的声明跟随 `residents.idle_timeout`，`0s` 是常驻。
fn idle(timeout: Duration) -> Cell {
    if timeout == IDLE_TIMEOUT_UNSET {
        return "residents.idle_timeout".into();
    }
    format!("{}s", timeout.as_secs()).into()
}
