use kxed::plugin::{Plugin, PluginDrain, PluginFuture, PluginStart};
use kxed::{App, NormalTask, RuntimeConfig, TaskContext, TaskFuture, TaskOptions, TaskService};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::{mpsc, oneshot};

#[derive(Default)]
struct Observed {
    active: AtomicUsize,
    completed_calls: AtomicUsize,
    failed_calls: AtomicUsize,
    drained_while_task_active: AtomicBool,
}

struct Service {
    requests: mpsc::Sender<oneshot::Sender<()>>,
    observed: Arc<Observed>,
}

struct Dependency(Arc<Observed>);

impl Plugin for Dependency {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            let (requests, mut receiver) = mpsc::channel::<oneshot::Sender<()>>(1);
            ctx.provide(Service {
                requests,
                observed: self.0.clone(),
            })?;
            let stop = ctx.stop_token();
            ctx.spawn("business-service", async move {
                loop {
                    tokio::select! {
                        biased;
                        () = stop.cancelled() => return Ok(()),
                        Some(reply) = receiver.recv() => { let _ = reply.send(()); }
                    }
                }
            })?;
            Ok(())
        })
    }

    fn drain<'a>(&'a mut self, _: PluginDrain) -> PluginFuture<'a> {
        Box::pin(async move {
            self.0
                .drained_while_task_active
                .store(self.0.active.load(Ordering::Acquire) > 0, Ordering::Release);
            Ok(())
        })
    }
}

struct ActiveTask(Arc<Observed>);

impl Drop for ActiveTask {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::AcqRel);
    }
}

#[kxed::task(mode = "normal", output = u32, error = String, max_input = 64, max_result = 128, kind = 63008)]
struct UsesService;

impl NormalTask for UsesService {
    fn run(self, ctx: TaskContext) -> TaskFuture<'static, Result<u32, String>> {
        Box::pin(async move {
            let service = ctx.app().state::<Service>().unwrap();
            service.observed.active.fetch_add(1, Ordering::AcqRel);
            let _active = ActiveTask(service.observed.clone());
            loop {
                let (reply, response) = oneshot::channel();
                if service.requests.send(reply).await.is_err() || response.await.is_err() {
                    service.observed.failed_calls.fetch_add(1, Ordering::AcqRel);
                    return Err("business service stopped while its Task was running".into());
                }
                service
                    .observed
                    .completed_calls
                    .fetch_add(1, Ordering::AcqRel);
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
    }
}

#[tokio::test]
async fn a_task_that_outlives_drain_is_released_before_its_business_service_stops() {
    let observed = Arc::new(Observed::default());
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .plugin(Dependency(observed.clone()))
        .start()
        .await
        .unwrap();
    let service = running.state::<TaskService>().unwrap();
    let _task = UsesService
        .submit(&service, TaskOptions::new(128).unwrap())
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        while observed.completed_calls.load(Ordering::Acquire) == 0 {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .unwrap();
    let shutdown = tokio::time::timeout(Duration::from_secs(16), running.shutdown())
        .await
        .unwrap();
    assert!(
        !observed.drained_while_task_active.load(Ordering::Acquire),
        "Task was still running when its dependency entered drain"
    );
    assert_eq!(observed.failed_calls.load(Ordering::Acquire), 0);
    assert_eq!(observed.active.load(Ordering::Acquire), 0);
    assert!(
        shutdown.is_err_and(|error| error.to_string().contains("Task")),
        "drain timeout must remain visible"
    );
}
