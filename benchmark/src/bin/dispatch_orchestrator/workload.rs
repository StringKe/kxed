use super::protocol::{Answer, Measurement, Mode, Work};
use kxed::__private::{DispatchReply, DISPATCH_KIND};
use kxed::{dispatch, AppCtx, AppErr};
use kxed_fabric::{Dest, FabricHandle, NodeId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

pub static COMPLETED: AtomicU64 = AtomicU64::new(0);
const IDENTITY: &str = concat!(env!("CARGO_CRATE_NAME"), "::calculate");

#[dispatch]
async fn calculate(_ctx: &AppCtx, work: Work) -> Result<Answer, AppErr> {
    Ok(compute(work).await)
}

async fn compute(work: Work) -> Answer {
    let value = if work.compute {
        kxed_bench::cpu::run(work.sequence).await
    } else {
        std::hint::black_box(work.sequence)
    };
    COMPLETED.fetch_add(1, Ordering::Relaxed);
    Answer {
        sequence: work.sequence,
        value,
        pid: std::process::id(),
    }
}

pub async fn run(
    fabric: &FabricHandle,
    app: &AppCtx,
    mode: Mode,
    compute: bool,
    first: u64,
    count: u64,
    window: usize,
) -> Result<Measurement, String> {
    if count > 16_384 || !(1..=128).contains(&window) || first.checked_add(count).is_none() {
        return Err("invalid dispatch workload".into());
    }
    let mut pending = JoinSet::new();
    let mut next = first;
    let mut answers = Vec::with_capacity(count as usize);
    let mut latency_micros = Vec::with_capacity(count as usize);
    let start = Instant::now();
    while next < first + count || !pending.is_empty() {
        while next < first + count && pending.len() < window {
            let work = Work {
                sequence: next,
                compute,
            };
            let fabric = fabric.clone();
            let app = app.clone();
            let submitted = Instant::now();
            pending.spawn(async move {
                let answer = execute(&fabric, &app, mode, work).await;
                (submitted.elapsed().as_micros() as u64, answer)
            });
            next += 1;
        }
        let (elapsed, answer) = pending
            .join_next()
            .await
            .ok_or("missing pending work")?
            .map_err(|error| error.to_string())?;
        answers.push(answer?);
        latency_micros.push(elapsed);
    }
    Ok(Measurement {
        elapsed_micros: start.elapsed().as_micros() as u64,
        answers,
        latency_micros,
    })
}

async fn execute(
    fabric: &FabricHandle,
    app: &AppCtx,
    mode: Mode,
    work: Work,
) -> Result<Answer, String> {
    match mode {
        Mode::Tokio => Ok(compute(work).await),
        Mode::Dispatch => calculate(app, work)
            .await
            .map_err(|error| error.to_string()),
        Mode::LocalAsk | Mode::PeerAsk => {
            let payload = kxed::__private::postcard_bytes(&work)
                .map_err(|error| format!("encode: {error:?}"))?;
            let frame = kxed::__private::dispatch_request_bytes(
                kxed::key_of(IDENTITY),
                IDENTITY,
                1,
                payload,
            )
            .map_err(|error| format!("dispatch envelope: {error:?}"))?;
            let target = if matches!(mode, Mode::LocalAsk) {
                Dest::Local
            } else {
                Dest::Node(NodeId(1))
            };
            let reply = fabric
                .ask(target, DISPATCH_KIND, frame, Duration::from_secs(10))
                .await
                .map_err(|error| format!("Fabric Ask: {error:?}"))?;
            match kxed::postcard_from::<DispatchReply<Answer, String>>(&reply) {
                Some(DispatchReply::Ok(answer)) => Ok(answer),
                Some(DispatchReply::BusinessErr(error)) => Err(error),
                None => Err("invalid dispatch reply".into()),
            }
        }
    }
}
