use super::*;

#[test]
fn ask_errors_map_to_transport_specific_http_statuses() {
    for (error, expected) in [
        (AskError::Busy, StatusCode::SERVICE_UNAVAILABLE),
        (AskError::Overloaded, StatusCode::SERVICE_UNAVAILABLE),
        (AskError::Closed, StatusCode::SERVICE_UNAVAILABLE),
        (AskError::PeerDead, StatusCode::SERVICE_UNAVAILABLE),
        (AskError::NoRoute, StatusCode::SERVICE_UNAVAILABLE),
        (AskError::TooLarge, StatusCode::BAD_GATEWAY),
        (AskError::Timeout, StatusCode::GATEWAY_TIMEOUT),
        (
            AskError::Handler(Bytes::from_static(b"dispatch schema mismatch")),
            StatusCode::SERVICE_UNAVAILABLE,
        ),
    ] {
        assert_eq!(
            AppErr::from(dispatch_error_from_ask(error)).status(),
            expected
        );
    }
    let handler =
        dispatch_error_from_ask(AskError::Handler(Bytes::from_static(b"handler failure")));
    assert_eq!(handler, DispatchError::Failed);
    assert_eq!(
        AppErr::from(handler).status(),
        StatusCode::INTERNAL_SERVER_ERROR
    );
}

#[tokio::test(start_paused = true)]
async fn child_shutdown_timeout_is_shared_across_all_tasks() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::Release);
    for _ in 0..32 {
        assert!(runtime.track_child_task(std::future::pending::<()>(), "runtime", "test"));
    }

    let started = Instant::now();
    let error = runtime
        .shutdown()
        .await
        .expect_err("pending child tasks must time out");
    assert!(
        error
            .to_string()
            .contains("child task drain exceeded the shutdown deadline")
    );
    // paused 时钟下耗时确定：共享一个 shutdown deadline 时远低于它，32 个子任务逐个套用期限时远高于它。
    const SHARED_DEADLINE_BOUND: Duration = Duration::from_secs(2);
    assert!(
        started.elapsed() < SHARED_DEADLINE_BOUND,
        "child timeouts were applied serially: {:?}",
        started.elapsed()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completed_child_tasks_remove_themselves_from_the_registry() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::Release);
    for _ in 0..1_000 {
        assert!(runtime.track_child_task(async {}, "runtime", "test"));
    }
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            if runtime.child_tasks_are_empty() {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("completed child handles remained registered");
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn saturated_admission_skips_registry_without_completion_hint() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::Release);
    let permits = runtime
        .connection_slots
        .clone()
        .try_acquire_many_owned(runtime.connection_capacity as u32)
        .expect("reserve every connection slot");
    let scans = runtime.child_tasks.lock().reap_scans;

    for _ in 0..32 {
        assert!(matches!(
            runtime.try_admit_connection(ConnectionProtocol::Tcp, None),
            Err(ConnectionReject::Busy)
        ));
    }
    assert_eq!(runtime.child_tasks.lock().reap_scans, scans);

    drop(permits);
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn completion_hint_reaps_handle_before_retrying_admission() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::Release);
    assert!(runtime.track_child_task(async {}, "runtime", "test"));
    let permits = runtime
        .connection_slots
        .clone()
        .try_acquire_many_owned((runtime.connection_capacity - 1) as u32)
        .expect("reserve remaining connection slots");

    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        loop {
            let finished = runtime
                .child_tasks
                .lock()
                .tasks
                .values()
                .all(TrackedChildTask::is_finished);
            if runtime.completed_child_tasks.load(Ordering::Acquire) > 0 && finished {
                break;
            }
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("child task did not publish its completion hint");
    let scans = runtime.child_tasks.lock().reap_scans;
    let admission = runtime
        .try_admit_connection(ConnectionProtocol::Tcp, None)
        .expect("completion hint should release a connection slot");
    assert_eq!(runtime.child_tasks.lock().reap_scans, scans + 1);
    assert_eq!(runtime.completed_child_tasks.load(Ordering::Acquire), 0);

    drop((admission, permits));
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn ready_metric_uses_the_same_live_predicate_as_readyz() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::SeqCst);
    assert!(runtime.is_ready());
    assert!(
        runtime
            .render_metrics()
            .lines()
            .any(|line| line == "kxed_ready 1")
    );

    runtime.begin_shutdown();
    assert!(!runtime.is_ready());
    assert!(
        runtime
            .render_metrics()
            .lines()
            .any(|line| line == "kxed_ready 0")
    );
    runtime.shutdown().await.expect("shutdown");
}

#[tokio::test]
async fn runtime_failure_lowers_readiness_and_is_returned_by_shutdown() {
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let runtime = boot_runtime(config, 1, Duration::from_secs(30), None)
        .await
        .expect("runtime");
    runtime.ready.store(true, Ordering::SeqCst);
    runtime
        .tasks
        .lock()
        .push(RuntimeTask::Plain(tokio::spawn(async {
            panic!("intentional runtime failure")
        })));
    tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, async {
        while !runtime.tasks.lock().iter().any(RuntimeTask::is_finished) {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("panicking runtime task did not finish");

    assert!(!runtime.is_ready());
    assert!(
        runtime
            .render_metrics()
            .lines()
            .any(|line| line == "kxed_ready 0")
    );
    let error = runtime
        .shutdown()
        .await
        .expect_err("runtime failure must reach shutdown");
    assert!(error.to_string().contains("runtime task"));
}

struct BarrierDropFlag(Arc<AtomicBool>);

impl Drop for BarrierDropFlag {
    fn drop(&mut self) {
        self.0.store(true, Ordering::Release);
    }
}

struct BarrierPendingHandler {
    started: Arc<tokio::sync::Notify>,
    dropped: Arc<AtomicBool>,
}

impl MailboxHandler for BarrierPendingHandler {
    fn on_tell(&self, _envelope: Envelope) {}

    fn on_ask(&self, _envelope: Envelope) -> crate::__private::DispatchFuture {
        let started = self.started.clone();
        let dropped = self.dropped.clone();
        Box::pin(async move {
            let _drop = BarrierDropFlag(dropped);
            started.notify_one();
            std::future::pending().await
        })
    }
}

struct RuntimeBarrierProbe {
    started: Arc<tokio::sync::Notify>,
    dropped: Arc<AtomicBool>,
    shutdown_polled: Arc<AtomicBool>,
}

impl Plugin for RuntimeBarrierProbe {
    async fn start(&mut self, ctx: plugin::PluginRun) -> plugin::PluginResult {
        let state = ctx.require_state::<FabricState>()?;
        state
            .handler
            .install(Arc::new(BarrierPendingHandler {
                started: self.started.clone(),
                dropped: self.dropped.clone(),
            }))
            .map_err(PluginError::message)?;
        let ask = state.fabric.ask(
            Dest::Local,
            kxed_runtime::fabric::KIND_TASK_STATUS,
            Bytes::new(),
            Duration::from_secs(30),
        );
        tokio::pin!(ask);
        tokio::select! {
            biased;
            _ = self.started.notified() => Ok(()),
            result = &mut ask => Err(format!(
                "pending shutdown probe completed during startup: {result:?}"
            ).into()),
        }
    }

    async fn shutdown(&mut self, _ctx: plugin::PluginStop) -> plugin::PluginResult {
        self.shutdown_polled.store(true, Ordering::Release);
        Ok(())
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn fabric_kernel_stops_after_plugin_shutdown() {
    let started = Arc::new(tokio::sync::Notify::new());
    let dropped = Arc::new(AtomicBool::new(false));
    let shutdown_polled = Arc::new(AtomicBool::new(false));
    let mut config = InternalFabricConfig::with_ephemeral_ports().expect("config");
    config.capabilities = ProcessCapabilities::PUBLIC_CONNECTIONS;
    let mut manager = PluginManager::new();
    let mut kernel = FabricKernel::boot(config, manager.readiness())
        .await
        .expect("Fabric kernel");
    manager
        .provide_framework_state(kernel.state())
        .expect("Fabric kernel state");
    manager
        .register(RuntimeBarrierProbe {
            started,
            dropped: dropped.clone(),
            shutdown_polled: shutdown_polled.clone(),
        })
        .expect("barrier probe");
    manager.boot().await.expect("plugin manager boot");
    let fabric = manager
        .app_state()
        .require::<FabricState>()
        .expect("Fabric state")
        .fabric
        .clone();
    assert!(fabric.is_running());

    manager.set_shutdown_timeout(Duration::ZERO);
    manager.shutdown().await.expect("plugin shutdown");
    let error = kernel
        .shutdown_by(Instant::now())
        .await
        .expect_err("expired Fabric drain must be reported");

    assert!(dropped.load(Ordering::Acquire));
    assert!(shutdown_polled.load(Ordering::Acquire));
    assert!(!fabric.is_running());
    assert!(
        error
            .to_string()
            .contains("Fabric shutdown exceeded the application deadline")
    );
}
