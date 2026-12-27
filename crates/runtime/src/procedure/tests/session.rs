use super::{as_user, state};
use crate::procedure::{
    CallRequest, Capabilities, Origin, Session, Streamed, WireOutput, mutation, subscription,
};
use kxed_core::{AppCtx, AppErr, StatusCode};
use serde_json::Value;
use std::sync::atomic::{AtomicUsize, Ordering};

static LOSSY_STARTED: AtomicUsize = AtomicUsize::new(0);

#[mutation(name = "test.session_charge")]
async fn session_charge(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(1)
}

#[mutation(name = "test.session_rename", idempotent)]
async fn session_rename(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(2)
}

#[mutation(name = "test.session_sweep", internal)]
async fn session_sweep(_ctx: &AppCtx) -> Result<u32, AppErr> {
    Ok(3)
}

#[subscription(name = "test.session_ticks")]
async fn session_ticks(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[subscription(name = "test.session_samples", delivery = "lossy")]
async fn session_samples(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    LOSSY_STARTED.fetch_add(1, Ordering::SeqCst);
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[subscription(name = "test.session_ledger", delivery = "reliable")]
async fn session_ledger(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

fn open(capabilities: Capabilities) -> Session {
    let ctx = as_user(&state(), "ann");
    Session::open(ctx, Origin::Remote { client_ip: None }, None, capabilities).unwrap()
}

async fn carried(capabilities: Capabilities, name: &str) -> Result<(), AppErr> {
    let request = CallRequest::new(name, Value::Null);
    open(capabilities)
        .call(request)
        .await
        .map(|output| match output {
            WireOutput::Value(_) | WireOutput::Stream(_) => (),
        })
}

fn unsupported(result: Result<(), AppErr>) -> bool {
    result.is_err_and(|error| {
        error.status() == StatusCode::BAD_REQUEST
            && error.code() == Some("procedure_not_supported_on_transport")
    })
}

#[tokio::test]
async fn udp_rejects_streams_before_execution_while_lossy_push_transports_carry_lossy_streams() {
    let before = LOSSY_STARTED.load(Ordering::SeqCst);
    assert!(unsupported(
        carried(Capabilities::UDP, "test.session_charge").await
    ));
    assert_eq!(
        carried(Capabilities::UDP, "test.session_rename").await,
        Ok(())
    );
    assert!(unsupported(
        carried(Capabilities::UDP, "test.session_ticks").await
    ));
    assert!(unsupported(
        carried(Capabilities::UDP, "test.session_samples").await
    ));
    assert_eq!(
        LOSSY_STARTED.load(Ordering::SeqCst),
        before,
        "UDP must reject lossy stream before invoking the handler"
    );
    assert!(unsupported(
        carried(Capabilities::UDP, "test.session_ledger").await
    ));

    let lossy_push = Capabilities {
        name: "lossy_push",
        server_push: true,
        ..Capabilities::UDP
    };
    assert!(unsupported(
        carried(lossy_push, "test.session_charge").await
    ));
    assert_eq!(carried(lossy_push, "test.session_rename").await, Ok(()));
    assert!(unsupported(carried(lossy_push, "test.session_ticks").await));
    assert_eq!(carried(lossy_push, "test.session_samples").await, Ok(()));
    assert_eq!(LOSSY_STARTED.load(Ordering::SeqCst), before + 1);
    assert!(unsupported(
        carried(lossy_push, "test.session_ledger").await
    ));
}

#[tokio::test]
async fn reliable_streams_need_a_transport_that_resumes() {
    for capabilities in [Capabilities::TAURI, Capabilities::LIVECELL] {
        assert!(
            unsupported(carried(capabilities, "test.session_ledger").await),
            "{}",
            capabilities.name
        );
        assert_eq!(
            carried(capabilities, "test.session_ticks").await,
            Ok(()),
            "{}",
            capabilities.name
        );
    }
    for capabilities in [Capabilities::HTTP, Capabilities::WS, Capabilities::TCP] {
        assert_eq!(
            carried(capabilities, "test.session_ledger").await,
            Ok(()),
            "{}",
            capabilities.name
        );
    }
}

#[tokio::test]
async fn every_transport_hides_internal_procedures_behind_the_same_404() {
    for capabilities in [
        Capabilities::HTTP,
        Capabilities::TAURI,
        Capabilities::LIVECELL,
        Capabilities::WS,
        Capabilities::TCP,
        Capabilities::UDP,
    ] {
        let hidden = carried(capabilities, "test.session_sweep")
            .await
            .unwrap_err();
        let unknown = carried(capabilities, "test.session_missing")
            .await
            .unwrap_err();
        assert_eq!(hidden.body(), unknown.body(), "{}", capabilities.name);
        assert_eq!(hidden.status(), StatusCode::NOT_FOUND);
    }
}

#[test]
fn in_process_code_does_not_open_a_transport_session() {
    let ctx = as_user(&state(), "ann");
    assert!(Session::open(ctx, Origin::InProcess, None, Capabilities::HTTP).is_err());
}

#[tokio::test]
#[ignore = "手动运行 release 基准，测量调用入口对已解码参数的处理"]
async fn bench_session_value_dispatch() {
    let session = open(Capabilities::HTTP);
    for size in [16, 4096, 65536, 1 << 20] {
        let count = (16 * 1024 * 1024 / size).clamp(16, 2048);
        let mut samples = [0; 9];
        for sample in &mut samples {
            let requests = (0..count)
                .map(|_| CallRequest::new("test.opt_dynamic", Value::String("a".repeat(size))))
                .collect::<Vec<_>>();
            let start = std::time::Instant::now();
            for request in requests {
                let WireOutput::Value(Value::String(value)) = session.call(request).await.unwrap()
                else {
                    panic!("the query did not return a string")
                };
                assert_eq!(value.len(), size);
                std::hint::black_box(value);
            }
            *sample = start.elapsed().as_nanos() / count as u128;
        }
        samples.sort_unstable();
        println!(
            "DISPATCH bytes={size} per_op_ns={}",
            samples[samples.len() / 2]
        );
    }
}
