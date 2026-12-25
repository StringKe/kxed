//! 流式 procedure 的生命周期：有界通道的背压、流期间的授权复查与 mutation 只复查身份。

use super::guard;
use crate::procedure::{
    AUTHZ_RECHECK_EVERY, Caller, ProcedureBind, STREAM_BUFFER, Streamed, WireOutput, find,
    mutation, subscription,
};
use futures_util::FutureExt;
use futures_util::stream::{BoxStream, StreamExt};
use kxed_core::auth::{
    Authorizer, AuthzDecision, AuthzError, AuthzRequest, BoxFuture, DenyReason, FilterPlan,
    FilterRequest,
};
use kxed_core::plugin::AppState;
use kxed_core::stream_guard::REVALIDATE_INTERVAL;
use kxed_core::{AppCtx, AppErr, Identity, RequestContext};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

static REVOKED: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
static DELETED: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
static PRODUCED: AtomicUsize = AtomicUsize::new(0);
static GRANT_READS: Mutex<BTreeMap<String, usize>> = Mutex::new(BTreeMap::new());
static DOC_READS: Mutex<BTreeMap<u64, usize>> = Mutex::new(BTreeMap::new());
const IMPORTED: u32 = 40;

pub(super) struct Doc;

/// 与 seaorm 的 `Found<E>` 同名同形的测试绑定，记录被删除后取不到。
#[derive(Debug)]
pub(super) struct Found<T>(u64, std::marker::PhantomData<T>);

impl ProcedureBind for Found<Doc> {
    type Key = u64;
    type Resource = u64;

    async fn bind(_ctx: &AppCtx, key: u64) -> Result<Self, AppErr> {
        *DOC_READS.lock().unwrap().entry(key).or_default() += 1;
        if DELETED.lock().unwrap().contains(&key) {
            return Err(AppErr::not_found());
        }
        Ok(Self(key, std::marker::PhantomData))
    }

    fn resource(&self) -> &u64 {
        &self.0
    }
}

struct StreamAuthorizer;

impl Authorizer for StreamAuthorizer {
    fn inspect<'a>(
        &'a self,
        req: &'a AuthzRequest,
    ) -> BoxFuture<'a, Result<AuthzDecision, AuthzError>> {
        Box::pin(async move {
            *GRANT_READS
                .lock()
                .unwrap()
                .entry(req.principal.id().to_owned())
                .or_default() += 1;
            if req.action == "doc.read" {
                let revoked = REVOKED.lock().unwrap().contains(req.principal.id());
                return if revoked {
                    Ok(AuthzDecision::deny(
                        Vec::new(),
                        DenyReason::NoMatchingPermit,
                        1,
                    ))
                } else {
                    Ok(AuthzDecision::allow(vec!["doc-read".to_owned()], 1))
                };
            }
            Ok(AuthzDecision::allow(vec!["doc-view".to_owned()], 1))
        })
    }

    fn plan_filter<'a>(
        &'a self,
        _req: &'a FilterRequest,
    ) -> BoxFuture<'a, Result<FilterPlan, AuthzError>> {
        Box::pin(async { Ok(FilterPlan::AllowAll) })
    }
}

#[subscription(name = "test.doc_ticks", permission = "doc.read")]
async fn doc_ticks(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[subscription(name = "test.doc_watch", can = "view")]
async fn doc_watch(_ctx: &AppCtx, _doc: Found<Doc>) -> Result<Streamed<u32>, AppErr> {
    Ok(Streamed::new(futures_util::stream::pending()))
}

#[mutation(name = "test.doc_import", permission = "doc.read")]
async fn doc_import(_ctx: &AppCtx) -> Result<Streamed<u32>, AppErr> {
    let rows = futures_util::stream::iter(0..IMPORTED).map(|row| {
        PRODUCED.fetch_add(1, Ordering::SeqCst);
        Ok(row)
    });
    Ok(Streamed::new(rows))
}

fn ctx(subject: &'static str) -> AppCtx {
    let state = AppState::default();
    let authorizer: Arc<dyn Authorizer> = Arc::new(StreamAuthorizer);
    state.insert("test", authorizer).unwrap();
    let request = RequestContext::new("request", state);
    let identity = Identity::new(guard(), subject, "session").unwrap();
    request.set_identity(Arc::new(identity)).unwrap();
    AppCtx::with_request(request)
}

async fn open(ctx: &AppCtx, name: &str, input: Value) -> BoxStream<'static, Result<Value, AppErr>> {
    let registration = find(name).expect("registered");
    match (registration.call)(ctx.clone(), Caller::in_process(), input).await {
        Ok(WireOutput::Stream(stream)) => stream.map(|item| item.map(|item| item.value)).boxed(),
        other => panic!("{name} did not open a stream: {:?}", other.err()),
    }
}

#[tokio::test(start_paused = true)]
async fn a_revoked_permission_closes_a_subscription_within_the_recheck_period() {
    let ctx = ctx("ivy");
    let mut stream = open(&ctx, "test.doc_ticks", Value::Null).await;
    let started = tokio::time::Instant::now();
    REVOKED.lock().unwrap().insert("ivy");
    let closed = stream.next().await.expect("an error frame").unwrap_err();
    assert_eq!(closed.code(), Some("forbidden"));
    assert!(started.elapsed() <= REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY);
    assert!(stream.next().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_deleted_record_closes_a_bound_subscription_with_not_found() {
    let ctx = ctx("joe");
    let mut stream = open(&ctx, "test.doc_watch", json!({ "id": 71 })).await;
    let started = tokio::time::Instant::now();
    DELETED.lock().unwrap().insert(71);
    let closed = stream.next().await.expect("an error frame").unwrap_err();
    assert_eq!(closed.code(), Some("not_found"));
    assert!(started.elapsed() <= REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY);
}

/// 同一会话同一个不绑定记录的 procedure 的多条流相位相同，一个复查周期里 `GuardAccess` 只被读一次；换一个会话照常各读各的。
#[tokio::test(start_paused = true)]
async fn streams_of_one_session_on_one_procedure_share_one_recheck() {
    let reads = |subject: &str| {
        GRANT_READS
            .lock()
            .unwrap()
            .get(subject)
            .copied()
            .unwrap_or(0)
    };
    let ctx = ctx("mia");
    let mut streams = Vec::new();
    for _ in 0..4 {
        streams.push(open(&ctx, "test.doc_ticks", Value::Null).await);
    }
    let opened = reads("mia");
    one_period(&mut streams).await;
    assert_eq!(
        reads("mia") - opened,
        1,
        "four streams, one session, one record: one read"
    );
    drop(streams);

    let other = self::ctx("nat");
    let left = open(&other, "test.doc_ticks", Value::Null).await;
    let right = open(&other, "test.doc_watch", json!({ "id": 5 })).await;
    let before = reads("nat");
    one_period(&mut [left, right]).await;
    assert_eq!(reads("nat") - before, 2, "two procedures are two reads");
}

/// 同一会话对同一条记录开多条绑定流：一个复查周期里按主键取数与 `grants` 各只一次；另一条记录各自取数。
#[tokio::test(start_paused = true)]
async fn streams_of_one_session_on_one_bound_record_read_the_record_once_per_recheck() {
    let doc = |id: u64| DOC_READS.lock().unwrap().get(&id).copied().unwrap_or(0);
    let grants = || GRANT_READS.lock().unwrap().get("oli").copied().unwrap_or(0);
    let ctx = ctx("oli");
    let mut streams = Vec::new();
    for _ in 0..4 {
        streams.push(open(&ctx, "test.doc_watch", json!({ "id": 9 })).await);
    }
    streams.push(open(&ctx, "test.doc_watch", json!({ "id": 10 })).await);
    let (nine, ten, granted) = (doc(9), doc(10), grants());
    assert_eq!((nine, ten), (4, 1), "each open binds its record once");
    one_period(&mut streams).await;
    assert_eq!(
        doc(9) - nine,
        1,
        "four streams on record 9: one primary-key read"
    );
    assert_eq!(doc(10) - ten, 1, "record 10 is read on its own");
    assert_eq!(grants() - granted, 2, "one grants read per record");
    drop(streams);
}

/// 消费端不读时生产端停在通道容量处；权限在流期间被撤销，mutation 流照样把已开始的导入交付完。
#[tokio::test(start_paused = true)]
async fn a_streaming_mutation_waits_for_its_reader_and_is_not_rechecked() {
    let ctx = ctx("kim");
    let mut stream = open(&ctx, "test.doc_import", Value::Null).await;
    assert_eq!(stream.next().await.unwrap().unwrap(), json!(0));
    REVOKED.lock().unwrap().insert("kim");
    tokio::time::sleep(REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY * 2).await;
    let produced = PRODUCED.load(Ordering::SeqCst);
    assert!(
        produced <= STREAM_BUFFER + 2,
        "the producer ran {produced} rows ahead of a stalled reader"
    );
    let rest: Vec<_> = stream.collect().await;
    assert_eq!(rest.len() + 1, IMPORTED as usize);
    assert!(rest.iter().all(Result::is_ok));
}

async fn one_period(streams: &mut [BoxStream<'static, Result<Value, AppErr>>]) {
    tokio::time::advance(REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY).await;
    for stream in streams {
        assert!(stream.next().now_or_never().is_none());
        assert!(stream.next().now_or_never().is_none());
    }
}

#[tokio::test(start_paused = true)]
async fn recheck_count_follows_distinct_apps_and_records_not_connection_count() {
    for apps in 1..=4 {
        for records in 1..=4 {
            let mut streams = Vec::new();
            for copies in 1..=apps {
                let ctx = ctx("matrix");
                for id in 100..100 + records {
                    for _ in 0..copies {
                        streams.push(open(&ctx, "test.doc_watch", json!({ "id": id })).await);
                    }
                }
            }
            let reads = || GRANT_READS.lock().unwrap()["matrix"];
            for _ in 0..2 {
                let before = reads();
                one_period(&mut streams).await;
                assert_eq!(
                    reads() - before,
                    apps * records,
                    "{apps} apps, {records} records"
                );
            }
        }
    }
}

#[tokio::test(start_paused = true)]
async fn a_late_reader_cannot_carry_a_previous_check_across_the_next_deadline() {
    let ctx = ctx("late");
    let mut stream = open(&ctx, "test.doc_ticks", Value::Null).await;
    let reads = || GRANT_READS.lock().unwrap()["late"];
    let opened = reads();
    for _ in 0..AUTHZ_RECHECK_EVERY {
        tokio::time::advance(REVALIDATE_INTERVAL).await;
        assert!(stream.next().now_or_never().is_none());
        if reads() > opened {
            break;
        }
    }
    assert_eq!(reads(), opened + 1);
    let period = REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY;
    tokio::time::advance(period * 2 - REVALIDATE_INTERVAL / 2).await;
    assert!(stream.next().now_or_never().is_none());
    assert_eq!(reads(), opened + 2);
    let revoked = tokio::time::Instant::now();
    REVOKED.lock().unwrap().insert("late");
    let closed = stream.next().await.unwrap().unwrap_err();
    assert_eq!(closed.code(), Some("forbidden"));
    assert!(
        revoked.elapsed() <= period,
        "closed after {:?}",
        revoked.elapsed()
    );
}

#[tokio::test(start_paused = true)]
async fn staggered_streams_release_the_group_when_its_last_reader_leaves() {
    let ctx = ctx("staggered");
    let identity = ctx.identity().unwrap();
    let baseline = Arc::strong_count(&identity);
    let reads = || GRANT_READS.lock().unwrap()["staggered"];
    for gap in 0..=AUTHZ_RECHECK_EVERY {
        let first = open(&ctx, "test.doc_ticks", Value::Null).await;
        tokio::time::advance(REVALIDATE_INTERVAL * gap).await;
        let second = open(&ctx, "test.doc_ticks", Value::Null).await;
        let mut pair = [first, second];
        one_period(&mut pair).await;
        let start = reads();
        for _ in 0..AUTHZ_RECHECK_EVERY {
            tokio::time::advance(REVALIDATE_INTERVAL).await;
            for stream in &mut pair {
                assert!(stream.next().now_or_never().is_none());
            }
        }
        assert_eq!(reads() - start, 1, "gap={gap}");
        let [first, second] = pair;
        drop(first);
        let start = reads();
        one_period(&mut [second]).await;
        assert_eq!(reads() - start, 1);
        assert_eq!(Arc::strong_count(&identity), baseline, "gap={gap}");
    }
}

#[tokio::test(start_paused = true)]
#[ignore = "manual release benchmark for simultaneous bound subscription checks"]
async fn bench_bound_subscription_rechecks() {
    for n in [16, 128, 1024, 4096, 8192, 16_384, 32_768, 65_536] {
        let ctx = ctx("measure");
        let mut streams = Vec::with_capacity(n);
        for id in 1000..1000 + n {
            streams.push(open(&ctx, "test.doc_watch", json!({ "id": id })).await);
        }
        let mut timings = [0; 5];
        for ns in &mut timings {
            tokio::time::advance(REVALIDATE_INTERVAL * AUTHZ_RECHECK_EVERY).await;
            let before = GRANT_READS.lock().unwrap()["measure"];
            let started = std::time::Instant::now();
            for stream in &mut streams {
                assert!(
                    tokio::task::unconstrained(stream.next())
                        .now_or_never()
                        .is_none()
                );
            }
            *ns = started.elapsed().as_nanos() / n as u128;
            assert_eq!(GRANT_READS.lock().unwrap()["measure"] - before, n);
        }
        timings.sort_unstable();
        println!("RECHECK n={n} per_op_ns={}", timings[2]);
    }
}
