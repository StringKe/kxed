//! `resident list` 是离线命令：只读编进 binary 的声明，不启动 plugin。

use kxed_core::command::{command_registrations, offline_state, CommandTier, ParsedArgs};
use kxed_core::{AppCtx, ConfigLoader};
use kxed_runtime::resident::{Resident, ResidentCtx, ResidentRegistration, IDLE_TIMEOUT_UNSET};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Unit;

struct Ledger;

impl Resident for Ledger {
    type Call = Unit;
    type Reply = Unit;
    type Error = Unit;
    const NAME: &'static str = "tests.list.ledger";
    const KEY: u64 = 47_001;
    const MAX_ENCODED_CALL_BYTES: usize = 512;
    const MAX_ENCODED_REPLY_BYTES: usize = 256;
    const IDLE_TIMEOUT: Duration = Duration::from_secs(90);

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, Unit> {
        Ok(Ledger)
    }

    async fn handle(&mut self, _call: Unit, _ctx: &ResidentCtx) -> Result<Unit, Unit> {
        Ok(Unit)
    }
}

inventory::submit! {
    ResidentRegistration {
        key: Ledger::KEY,
        name: Ledger::NAME,
        type_path: concat!(module_path!(), "::Ledger"),
        max_call_bytes: Ledger::MAX_ENCODED_CALL_BYTES,
        max_reply_bytes: Ledger::MAX_ENCODED_REPLY_BYTES,
        idle_timeout: Ledger::IDLE_TIMEOUT,
        erased: kxed_runtime::resident::erased_resident::<Ledger>,
    }
}

inventory::submit! {
    ResidentRegistration {
        key: 47_002,
        name: "tests.list.room",
        type_path: concat!(module_path!(), "::Room"),
        max_call_bytes: 1_024,
        max_reply_bytes: 1_024,
        idle_timeout: IDLE_TIMEOUT_UNSET,
        erased: kxed_runtime::resident::erased_resident::<Ledger>,
    }
}

#[tokio::test]
async fn resident_list_runs_offline_and_lists_every_declaration() {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == ["resident", "list"])
        .expect("resident list is declared");
    assert_eq!(registration.tier, CommandTier::Offline);
    let repository = ConfigLoader::testing().load().unwrap();
    let ctx = AppCtx::new(offline_state(repository).unwrap());
    let parsed = (registration.parse)(&ParsedArgs::new()).unwrap();
    let output = (registration.run)(parsed, ctx).await.unwrap();
    assert_eq!(
        output.to_json(),
        json!([
            {
                "name": "tests.list.ledger",
                "messages": [],
                "idle_timeout": "90s",
                "max_call_bytes": 512,
                "max_reply_bytes": 256,
                "source": concat!(module_path!(), "::Ledger"),
            },
            {
                "name": "tests.list.room",
                "messages": [],
                "idle_timeout": "residents.idle_timeout",
                "max_call_bytes": 1_024,
                "max_reply_bytes": 1_024,
                "source": concat!(module_path!(), "::Room"),
            },
        ])
    );
}
