use super::*;
use kxed_core::{CallFailure, FailureClass, StatusCode};
use std::sync::Mutex;

type Log = Arc<Mutex<Vec<String>>>;

struct Recorder {
    name: &'static str,
    log: Log,
    refuse: Option<StatusCode>,
    after: bool,
}

impl TaskMiddleware for Recorder {
    fn handle<'a>(
        &'a self,
        _ctx: &'a TaskCtx,
        next: TaskNext<'a>,
    ) -> TaskFuture<'a, Result<(), AppErr>> {
        Box::pin(async move {
            self.push(format!("{} in", self.name));
            if let (Some(status), false) = (self.refuse, self.after) {
                return Err(AppErr::new(status, "refused"));
            }
            next.run().await?;
            self.push(format!("{} out", self.name));
            match self.refuse {
                Some(status) => Err(AppErr::new(status, "refused")),
                None => Ok(()),
            }
        })
    }
}

impl Recorder {
    fn push(&self, entry: String) {
        self.log.lock().unwrap().push(entry);
    }
}

fn chain(log: &Log, layers: &[(&'static str, Option<StatusCode>, bool)]) -> Chain {
    layers
        .iter()
        .map(|&(name, refuse, after)| {
            let layer: Arc<dyn TaskMiddleware> = Arc::new(Recorder {
                name,
                log: log.clone(),
                refuse,
                after,
            });
            layer
        })
        .collect()
}

fn handler(log: &Log) -> TaskFuture<'static, u32> {
    let log = log.clone();
    Box::pin(async move {
        log.lock().unwrap().push("handler".to_owned());
        7
    })
}

fn entries(log: &Log) -> Vec<String> {
    log.lock().unwrap().clone()
}

#[tokio::test]
async fn middleware_wraps_the_handler_in_registration_order() {
    let log = Log::default();
    let chain = chain(&log, &[("outer", None, false), ("inner", None, false)]);
    let verdict = wrap(&chain, &TaskCtx::probe(), handler(&log)).await;
    assert!(matches!(verdict, Verdict::Ran(7)));
    assert_eq!(
        entries(&log),
        ["outer in", "inner in", "handler", "inner out", "outer out"]
    );
}

#[tokio::test]
async fn middleware_that_refuses_before_next_keeps_the_handler_from_running() {
    let log = Log::default();
    let chain = chain(
        &log,
        &[
            ("outer", None, false),
            ("gate", Some(StatusCode::SERVICE_UNAVAILABLE), false),
        ],
    );
    let Verdict::Refused { error, ran } = wrap(&chain, &TaskCtx::probe(), handler(&log)).await
    else {
        panic!("the gate refused the attempt");
    };
    assert!(!ran);
    assert_eq!(error.class(), FailureClass::NotExecuted);
    assert_eq!(entries(&log), ["outer in", "gate in"]);
}

#[tokio::test]
async fn middleware_that_fails_after_next_reports_that_the_handler_ran() {
    let log = Log::default();
    let chain = chain(
        &log,
        &[("audit", Some(StatusCode::INTERNAL_SERVER_ERROR), true)],
    );
    let Verdict::Refused { error, ran } = wrap(&chain, &TaskCtx::probe(), handler(&log)).await
    else {
        panic!("the audit layer failed the attempt");
    };
    assert!(ran);
    assert_eq!(error.class(), FailureClass::Indeterminate);
    assert_eq!(entries(&log), ["audit in", "handler", "audit out"]);
}

struct Skip;

impl TaskMiddleware for Skip {
    fn handle<'a>(
        &'a self,
        _ctx: &'a TaskCtx,
        _next: TaskNext<'a>,
    ) -> TaskFuture<'a, Result<(), AppErr>> {
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn middleware_that_skips_next_counts_as_not_executed() {
    let log = Log::default();
    let chain: Chain = Arc::new([Arc::new(Skip) as Arc<dyn TaskMiddleware>]);
    let Verdict::Refused { error, ran } = wrap(&chain, &TaskCtx::probe(), handler(&log)).await
    else {
        panic!("a skipped handler is not a result");
    };
    assert!(!ran);
    assert_eq!(error.class(), FailureClass::NotExecuted);
    assert!(entries(&log).is_empty());
}
