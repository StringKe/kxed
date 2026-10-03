use super::*;

#[derive(Clone, Copy)]
enum ProbeStart {
    Succeed,
    Fail,
    Stall,
}

struct KernelOwnershipProbe {
    fabric: Option<FabricHandle>,
    sender: Option<tokio::sync::oneshot::Sender<FabricHandle>>,
    start: ProbeStart,
    shutdown_saw_running: Arc<AtomicBool>,
}

impl Plugin for KernelOwnershipProbe {
    fn start<'a>(&'a mut self, ctx: plugin::PluginStart) -> plugin::PluginFuture<'a> {
        Box::pin(async move {
            let fabric = ctx.require_state::<FabricState>()?.fabric.clone();
            self.fabric = Some(fabric.clone());
            if let Some(sender) = self.sender.take() {
                let _ = sender.send(fabric);
            }
            match self.start {
                ProbeStart::Succeed => Ok(()),
                ProbeStart::Fail => Err("kernel ownership probe start failure".into()),
                ProbeStart::Stall => std::future::pending().await,
            }
        })
    }

    fn shutdown<'a>(&'a mut self, _ctx: plugin::PluginShutdown) -> plugin::PluginFuture<'a> {
        let fabric_running = self.fabric.as_ref().is_some_and(FabricHandle::is_running);
        let observed = self.shutdown_saw_running.clone();
        Box::pin(async move {
            observed.store(fabric_running, Ordering::Release);
            Ok(())
        })
    }
}

struct KernelDropProbe {
    fabric: FabricHandle,
    drop_saw_running: Arc<AtomicBool>,
}

impl Plugin for KernelDropProbe {}

impl Drop for KernelDropProbe {
    fn drop(&mut self) {
        self.drop_saw_running
            .store(self.fabric.is_running(), Ordering::Release);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn explicit_shutdown_stops_plugins_before_fabric_kernel() {
    let (app, receiver, observed) = kernel_probe_app(ProbeStart::Succeed);
    let running = app.start().await.expect("kernel ownership app");
    let fabric = receiver.await.expect("Fabric handle");

    running.shutdown().await.expect("explicit shutdown");

    assert!(observed.load(Ordering::Acquire));
    assert!(!fabric.is_running());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn startup_failure_stops_plugins_before_fabric_kernel() {
    let (app, receiver, observed) = kernel_probe_app(ProbeStart::Fail);
    let result = app.start().await;
    if let Ok(running) = result {
        running.shutdown().await.expect("unexpected app shutdown");
        panic!("failing plugin unexpectedly started");
    }
    let fabric = receiver.await.expect("Fabric handle");

    assert!(observed.load(Ordering::Acquire));
    assert!(!fabric.is_running());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn dropped_running_stops_plugins_before_fabric_kernel() {
    let (app, receiver, observed) = kernel_probe_app(ProbeStart::Succeed);
    let running = app.start().await.expect("kernel ownership app");
    let fabric = receiver.await.expect("Fabric handle");
    drop(running);

    tokio::time::timeout(Duration::from_secs(2), async {
        while fabric.is_running() {
            tokio::task::yield_now().await;
        }
    })
    .await
    .expect("dropped runtime did not stop Fabric");
    assert!(observed.load(Ordering::Acquire));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn cancelled_start_shuts_down_started_plugins_before_fabric_kernel() {
    let (app, receiver, observed) = kernel_probe_app(ProbeStart::Stall);
    let start = tokio::spawn(app.start());
    let fabric = receiver.await.expect("Fabric handle");
    start.abort();
    assert!(start.await.is_err_and(|error| error.is_cancelled()));

    tokio::time::timeout(Duration::from_secs(5), async {
        while fabric.is_running() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("cancelled startup did not stop Fabric");
    assert!(observed.load(Ordering::Acquire));
}

#[test]
fn owner_drop_without_current_tokio_runtime_keeps_shutdown_order() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("Tokio runtime");
    let observed = Arc::new(AtomicBool::new(false));
    let (owner, fabric) = runtime.block_on(async {
        let config = InternalFabricConfig::with_ephemeral_ports().expect("Fabric config");
        let manager = PluginManager::new();
        let kernel = FabricKernel::boot(config, manager.readiness())
            .await
            .expect("Fabric kernel");
        let fabric = kernel.state().fabric;
        let mut owner = RuntimeOwner::new(manager, kernel);
        owner.provide_kernel_state().expect("Fabric state");
        owner
            .plugins_mut()
            .register(KernelDropProbe {
                fabric: fabric.clone(),
                drop_saw_running: observed.clone(),
            })
            .expect("drop probe");
        owner.plugins_mut().boot().await.expect("plugin boot");
        (owner, fabric)
    });

    drop(owner);

    assert!(observed.load(Ordering::Acquire));
    assert!(!fabric.is_running());
    drop(runtime);
}

fn kernel_probe_app(
    start: ProbeStart,
) -> (
    App,
    tokio::sync::oneshot::Receiver<FabricHandle>,
    Arc<AtomicBool>,
) {
    let (sender, receiver) = tokio::sync::oneshot::channel();
    let shutdown_saw_running = Arc::new(AtomicBool::new(false));
    let app = App::new()
        .runtime_config(RuntimeConfig::ephemeral().expect("ephemeral config"))
        .http_bind("127.0.0.1:0".parse().unwrap())
        .tcp_bind("127.0.0.1:0".parse().unwrap())
        .udp_bind("127.0.0.1:0".parse().unwrap())
        .plugin(KernelOwnershipProbe {
            fabric: None,
            sender: Some(sender),
            start,
            shutdown_saw_running: shutdown_saw_running.clone(),
        });
    (app, receiver, shutdown_saw_running)
}
