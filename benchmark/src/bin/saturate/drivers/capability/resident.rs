use super::{finish, start_app};
use crate::run::{saturate, LoadFuture, Outcome, Overflow, Plan, Report};
use kxed::app::AppCtxAccess as _;
use kxed::prelude::{Deserialize, Serialize};
use kxed::resident::{ResidentCallError, ResidentCtx, ResidentId, ResidentService};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Touch;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Ack;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct HolderError;

/// 常驻实体：`idle = "0s"` 让已激活实例一直占住名额，只有显式 `stop` 才归还。
/// 一次 `Touch` 编码为消息键 varint（至多 10 字节）、消息体长度 1 字节与 CBOR 单元值 1 字节，上限取 64 留出余量。
struct Holder;

#[kxed::resident(error = HolderError, max_call = 64, max_reply = 64, idle = "0s")]
impl kxed::resident::Resident for Holder {
    async fn activate(_ctx: &ResidentCtx) -> Result<Self, HolderError> {
        Ok(Holder)
    }
}

#[kxed::handles]
impl kxed::resident::Handles<Touch> for Holder {
    type Reply = Ack;

    async fn handle(&mut self, _call: Touch, _ctx: &ResidentCtx) -> Result<Ack, HolderError> {
        Ok(Ack)
    }
}

/// 每 4 次操作停用 1 个实体、冷激活 3 个新 id：名额始终满，新激活只能落在停用腾出的名额里。
struct Churn {
    service: Arc<ResidentService>,
    live: Mutex<VecDeque<ResidentId>>,
    serial: AtomicU64,
}

impl Churn {
    fn live(&self) -> std::sync::MutexGuard<'_, VecDeque<ResidentId>> {
        self.live
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
    }

    async fn activate(&self) -> Result<Outcome, String> {
        let serial = self.serial.fetch_add(1, Ordering::Relaxed);
        let id = ResidentId::new(format!("sat-{serial}")).map_err(|error| error.to_string())?;
        match self
            .service
            .resident::<Holder>(id.clone())
            .call(Touch)
            .await
        {
            Ok(Ack) => {
                self.live().push_back(id);
                Ok(Outcome::Accepted)
            }
            Err(ResidentCallError::Busy) => Ok(Outcome::Rejected),
            Err(other) => Err(format!("resident call: {other:?}")),
        }
    }

    async fn stop(&self, id: ResidentId) -> Result<Outcome, String> {
        match self.service.resident::<Holder>(id).stop().await {
            Ok(true) => Ok(Outcome::Accepted),
            Ok(false) => Err("a live resident was already inactive".into()),
            Err(error) => Err(format!("resident stop: {error:?}")),
        }
    }

    async fn churn(&self, turn: u64) -> Result<Outcome, String> {
        let victim = turn
            .is_multiple_of(4)
            .then(|| self.live().pop_front())
            .flatten();
        match victim {
            Some(id) => self.stop(id).await,
            None => self.activate().await,
        }
    }
}

/// 默认上限 16384；`call_retry.max_attempts = 1` 让 `Busy` 直接交给调用方，重试退避属于 L29，不混进本边界的延迟。
pub(in crate::drivers) async fn instances(window: Duration) -> Result<Report, String> {
    let overrides = [(
        "residents.call_retry.max_attempts",
        kxed::serde_json::json!(1),
    )];
    let running = start_app(&overrides).await?;
    let report = match running.state::<ResidentService>() {
        Some(service) => drive(window, service).await,
        None => Err("App omitted ResidentService".into()),
    };
    finish(running, report).await
}

async fn drive(window: Duration, service: Arc<ResidentService>) -> Result<Report, String> {
    let capacity = service.metrics_snapshot().instance_limit;
    let churn = Arc::new(Churn {
        service,
        live: Mutex::new(VecDeque::with_capacity(capacity)),
        serial: AtomicU64::new(0),
    });
    for _ in 0..capacity / 256 {
        let batch = (0..256).map(|_| churn.activate());
        for outcome in futures_util::future::join_all(batch).await {
            if !matches!(outcome?, Outcome::Accepted) {
                return Err("resident capacity rejected an activation below its limit".into());
            }
        }
    }
    if churn.service.active() != capacity {
        return Err(format!(
            "{} residents active after filling {capacity}",
            churn.service.active()
        ));
    }
    let turn = Arc::new(AtomicU64::new(0));
    let load = {
        let churn = churn.clone();
        move || -> LoadFuture {
            let (churn, turn) = (churn.clone(), turn.fetch_add(1, Ordering::Relaxed));
            Box::pin(async move { churn.churn(turn).await })
        }
    };
    let probe = stopped_and_served(churn);
    let plan = Plan {
        concurrency: 64,
        p99_limit: Duration::from_millis(50),
        overflow: Overflow::Rejects,
    };
    saturate(window, plan, load, probe).await
}

async fn stopped_and_served(churn: Arc<Churn>) -> Result<(), String> {
    if churn.service.metrics_snapshot().activate_reject_capacity == 0 {
        return Err("the instance budget never rejected an activation".into());
    }
    let live: Vec<ResidentId> = churn.live().drain(..).collect();
    for chunk in live.chunks(256) {
        let stops = chunk.iter().cloned().map(|id| churn.stop(id));
        for outcome in futures_util::future::join_all(stops).await {
            outcome?;
        }
    }
    while churn.service.active() != 0 {
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    match churn.activate().await? {
        Outcome::Accepted => Ok(()),
        Outcome::Rejected => Err("an empty instance budget still rejected an activation".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_touch_fits_the_declared_call_and_reply_limits() {
        let running = start_app(&[]).await.unwrap();
        let service = running.state::<ResidentService>().expect("ResidentService");
        let id = ResidentId::new("sat-probe").unwrap();
        let reply = service.resident::<Holder>(id.clone()).call(Touch).await;
        let stopped = service.resident::<Holder>(id).stop().await;
        running.shutdown().await.unwrap();
        assert!(matches!(reply, Ok(Ack)), "{reply:?}");
        assert!(matches!(stopped, Ok(true)), "{stopped:?}");
    }
}
