//! Resident 回调的审计操作者：调用方的请求身份不随 envelope 进入实体 task，
//! activate、handle 与 deactivate 看到的都是内部操作者 `resident`。

use kxed_core::audit::{current_actor, within_actor, Actor};
use kxed_core::plugin::AppState;
use kxed_resident::{
    DeactivateReason, Resident, ResidentCtx, ResidentId, ResidentService, ResidentSettings,
};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static SEEN: Mutex<Vec<(&'static str, Actor)>> = Mutex::new(Vec::new());

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Touch;

struct Recorder;

impl Resident for Recorder {
    type Call = Touch;
    type Reply = Touch;
    type Error = String;
    const NAME: &'static str = "kxed.resident.tests.audit-actor";
    const KEY: u64 = 41_500;
    const MAX_ENCODED_CALL_BYTES: usize = 64;
    const MAX_ENCODED_REPLY_BYTES: usize = 64;
    const IDLE_TIMEOUT: Duration = Duration::ZERO;

    async fn activate(_ctx: &ResidentCtx) -> Result<Self, String> {
        SEEN.lock().unwrap().push(("activate", current_actor()));
        Ok(Recorder)
    }

    async fn handle(&mut self, call: Touch, _ctx: &ResidentCtx) -> Result<Touch, String> {
        SEEN.lock().unwrap().push(("handle", current_actor()));
        Ok(call)
    }

    async fn deactivate(&mut self, _reason: DeactivateReason, _ctx: &ResidentCtx) {
        SEEN.lock().unwrap().push(("deactivate", current_actor()));
    }
}

#[tokio::test]
async fn callbacks_run_as_the_resident_actor_not_the_caller() {
    let service =
        Arc::new(ResidentService::new(ResidentSettings::default(), AppState::default()).unwrap());
    let recorder = service.resident::<Recorder>(ResidentId::new("room-1").unwrap());
    let caller = Actor::new("user", "7").unwrap();
    let reply = within_actor(caller.clone(), async {
        let reply = recorder.call(Touch).await;
        assert_eq!(current_actor(), caller);
        reply
    })
    .await;
    assert_eq!(reply, Ok(Touch));
    assert_eq!(recorder.stop().await, Ok(true));
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while service.active() != 0 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();

    let seen = SEEN.lock().unwrap().clone();
    let phases: Vec<_> = seen.iter().map(|(phase, _)| *phase).collect();
    assert_eq!(phases, ["activate", "handle", "deactivate"]);
    assert!(seen.iter().all(|(_, actor)| *actor == Actor::resident()));
}
