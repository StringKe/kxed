use super::protocol::{Answer, Measurement, Mode, Outcome, Work};
use kxed::__private::{DispatchReply, DISPATCH_KIND};
use kxed::dispatch::DispatchError;
use kxed::{dispatch, AppCtx, AppErr, CallFailure as _};
use kxed_runtime::fabric::{Dest, FabricHandle, NodeId};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;

pub static COMPLETED: AtomicU64 = AtomicU64::new(0);
pub static HELD: AtomicU64 = AtomicU64::new(0);
const IDENTITY: &str = "calculate";
/// 单次 Run 的调用数上限，要容得下 `LIGHT_CALLS`；回复里每次调用带一条应答与耗时，约 50 字节。
const MAX_RUN_CALLS: u64 = 262_144;

/// 执行方进入函数体后一直不返回，故障注入时调用一定在途。
#[dispatch]
async fn hold(_ctx: &AppCtx) -> Result<u32, DispatchError> {
    HELD.fetch_add(1, Ordering::Relaxed);
    std::future::pending().await
}

#[dispatch]
async fn ping(_ctx: &AppCtx) -> Result<u32, DispatchError> {
    Ok(std::process::id())
}

pub async fn held_call(app: &AppCtx) -> Outcome {
    let started = Instant::now();
    outcome(hold(app).await, started)
}

pub async fn probe(app: &AppCtx) -> Outcome {
    let started = Instant::now();
    outcome(ping(app).await, started)
}

fn outcome(result: Result<u32, DispatchError>, started: Instant) -> Outcome {
    let elapsed_micros = started.elapsed().as_micros() as u64;
    match result {
        Ok(pid) => Outcome {
            code: None,
            class: None,
            pid: Some(pid),
            elapsed_micros,
        },
        Err(error) => Outcome {
            code: Some(error.code().to_owned()),
            class: Some(format!("{:?}", error.class())),
            pid: None,
            elapsed_micros,
        },
    }
}

#[dispatch]
async fn calculate(_ctx: &AppCtx, work: Work) -> Result<Answer, AppErr> {
    Ok(compute(work).await)
}

#[dispatch]
async fn add(_ctx: &AppCtx, left: u64, right: u64) -> Result<u64, AppErr> {
    COMPLETED.fetch_add(1, Ordering::Relaxed);
    Ok(std::hint::black_box(left) + right)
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
    if count > MAX_RUN_CALLS || !(1..=128).contains(&window) || first.checked_add(count).is_none() {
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

fn round_trip<T>(value: &T) -> Result<T, String>
where
    T: kxed::prelude::Serialize + for<'de> kxed::prelude::Deserialize<'de>,
{
    let bytes =
        kxed::__private::payload_bytes(value).map_err(|error| format!("encode: {error:?}"))?;
    kxed::__private::decode_payload(&bytes).ok_or_else(|| "decode".to_string())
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
        Mode::Codec => {
            let decoded = round_trip(&work)?;
            round_trip(&compute(decoded).await)
        }
        Mode::NativeAdd => {
            let value = add(app, work.sequence, 0)
                .await
                .map_err(|error| error.to_string())?;
            Ok(Answer {
                sequence: work.sequence,
                value,
                pid: std::process::id(),
            })
        }
        Mode::LocalAsk | Mode::PeerAsk => {
            let payload = kxed::__private::payload_bytes(&work)
                .map_err(|error| format!("encode: {error:?}"))?;
            let frame = kxed::__private::dispatch_request_bytes(
                kxed::__private::key_of(IDENTITY),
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
            match kxed::__private::decode_payload::<DispatchReply<Answer, String>>(&reply) {
                Some(DispatchReply::Ok(answer)) => Ok(answer),
                Some(DispatchReply::BusinessErr(error)) => Err(error),
                None => Err("invalid dispatch reply".into()),
            }
        }
    }
}
