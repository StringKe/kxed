use crate::support;

use bytes::Bytes;
use kxed_core::plugin::{Plugin, PluginDependencies, PluginFuture, PluginManager, PluginReady};
use kxed_task::{
    CronSchedule, CronScheduleError, InstanceTrigger, RemoteExecuteReply, RemoteExecuteRequest,
    RemoteRejection, TaskId, TaskOptions, TaskOrigin, TaskOutcome, TaskPlugin, TaskService,
    TaskSettings, TaskSpec, TaskSubmitError,
};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use support::{CountingTask, COUNTING_RUNS, SERIALIZATIONS, SERIAL_TEST};

fn options() -> TaskOptions {
    TaskOptions::new(64).unwrap()
}

fn schedule() -> CronSchedule {
    CronSchedule::parse("0 0 * * * * *").unwrap()
}

fn remote_request() -> Bytes {
    Bytes::from(
        postcard::to_allocvec(&RemoteExecuteRequest {
            kind: CountingTask::KIND,
            identity: CountingTask::IDENTITY.to_owned(),
            version: CountingTask::VERSION,
            task_id: TaskId::from_bytes([17; 16]),
            attempt: 0,
            origin: TaskOrigin::Instance(InstanceTrigger::Now),
            context_deadline_unix_millis: None,
            idempotency_key: None,
            result_limit: 64,
            payload: Bytes::from(postcard::to_allocvec(&7_u8).unwrap()),
            affinity: None,
            actor: None,
            attempt_deadline_unix_millis: None,
        })
        .unwrap(),
    )
}

async fn root_and_cron_rejected(service: &TaskService) -> bool {
    let root = service
        .submit(CountingTask(1), InstanceTrigger::Now, options())
        .await;
    let cron = service
        .schedule_cron(CountingTask(2), schedule(), options())
        .await;
    matches!(root, Err(TaskSubmitError::Closed)) && matches!(cron, Err(CronScheduleError::Closed))
}

struct FailingReady;

impl Plugin for FailingReady {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<TaskPlugin>();
    }

    fn ready<'a>(&'a mut self, _: PluginReady) -> PluginFuture<'a> {
        Box::pin(async { Err("injected readiness failure".into()) })
    }
}

#[tokio::test]
async fn uncommitted_task_service_rejects_local_cron_and_remote_work() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.register(FailingReady).unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<CountingTask>().unwrap();

    let rejected = root_and_cron_rejected(&service).await;
    let remote = service
        .accept_remote_execution(remote_request())
        .await
        .unwrap();
    let remote: RemoteExecuteReply = postcard::from_bytes(&remote).unwrap();
    let startup = manager.ready().await;
    let cleanup = manager.shutdown().await;
    let effects = COUNTING_RUNS.load(Ordering::Acquire);
    let encoded = SERIALIZATIONS.load(Ordering::Acquire);
    assert!(startup.is_err());
    assert!(rejected && matches!(remote, RemoteExecuteReply::Rejected(RemoteRejection::Closed)), "startup={startup:?}, cleanup={cleanup:?}, rejected={rejected}, remote={remote:?}, effects={effects}, encoded={encoded}");
    assert_eq!(effects, 0);
    assert_eq!(
        encoded, 0,
        "uncommitted local work reached payload encoding"
    );
}

struct FailingService(Arc<AtomicBool>);

impl Plugin for FailingService {
    fn dependencies(&self, dependencies: &mut PluginDependencies) {
        dependencies.require::<TaskPlugin>();
    }

    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let service = ctx.require_state::<TaskService>()?;
            service.register_normal::<CountingTask>().unwrap();
            let rejected = self.0.clone();
            ctx.spawn("startup-probe", async move {
                rejected.store(root_and_cron_rejected(&service).await, Ordering::Release);
                Err("injected service startup failure".into())
            })
        })
    }
}

#[tokio::test]
async fn service_startup_poll_cannot_admit_task_or_cron_before_active() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let rejected = Arc::new(AtomicBool::new(false));
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.register(FailingService(rejected.clone())).unwrap();
    let startup = manager.boot().await;
    let cleanup = manager.shutdown().await;
    let effects = COUNTING_RUNS.load(Ordering::Acquire);
    let encoded = SERIALIZATIONS.load(Ordering::Acquire);
    assert!(startup.is_err());
    assert!(
        rejected.load(Ordering::Acquire),
        "startup={startup:?}, cleanup={cleanup:?}, effects={effects}, encoded={encoded}"
    );
    assert_eq!(effects, 0);
    assert_eq!(encoded, 0);
}

#[tokio::test]
async fn committed_plugin_and_standalone_services_are_immediately_available() {
    let _serial = SERIAL_TEST.lock().await;
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    let standalone = TaskService::new(TaskSettings::default()).unwrap();
    for service in [service.as_ref(), &standalone] {
        service.register_normal::<CountingTask>().unwrap();
        let handle = service
            .submit(CountingTask(3), InstanceTrigger::Now, options())
            .await
            .unwrap();
        assert_eq!(
            handle.result().await.unwrap().as_ref(),
            &TaskOutcome::Succeeded(3)
        );
        let cron = service
            .schedule_cron(CountingTask(4), schedule(), options())
            .await
            .unwrap();
        cron.cancel().await.unwrap();
        let remote = service
            .accept_remote_execution(remote_request())
            .await
            .unwrap();
        assert!(matches!(
            postcard::from_bytes::<RemoteExecuteReply>(&remote).unwrap(),
            RemoteExecuteReply::Success(_)
        ));
    }
    manager.shutdown().await.unwrap();
    standalone.shutdown().await.unwrap();
}

#[tokio::test]
async fn drain_closes_external_admission_and_rejects_new_remote_work() {
    let _serial = SERIAL_TEST.lock().await;
    SERIALIZATIONS.store(0, Ordering::Release);
    COUNTING_RUNS.store(0, Ordering::Release);
    let mut manager = PluginManager::new();
    manager
        .register(TaskPlugin::new(TaskSettings::default()))
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<CountingTask>().unwrap();

    service.drain().await.unwrap();
    let rejected = root_and_cron_rejected(&service).await;
    let remote = service
        .accept_remote_execution(remote_request())
        .await
        .unwrap();
    let remote: RemoteExecuteReply = postcard::from_bytes(&remote).unwrap();
    let cleanup = manager.shutdown().await;
    assert!(rejected, "drain must close external admission");
    assert!(
        matches!(
            remote,
            RemoteExecuteReply::Rejected(RemoteRejection::Closed)
        ),
        "drain must reject new inbound remote work before the handler runs: {remote:?}, cleanup={cleanup:?}"
    );
    assert_eq!(COUNTING_RUNS.load(Ordering::Acquire), 0);
}
