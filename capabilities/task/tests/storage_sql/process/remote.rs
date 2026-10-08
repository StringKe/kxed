use super::super::routing::ReceiverOnly;
use super::worker::{HostState, ProcessTask, Worker};
use super::{options, settings, settled, until, DatabaseFixture};
use bytes::Bytes;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::PluginHarness;
use kxed_task::storage::SqlTaskStore;
use kxed_task::{
    RemoteExecuteError, RemoteExecuteFuture, TaskAffinity, TaskOutcome, TaskPlugin, TaskRoute,
    TaskRouteAdapter, TaskService, MAX_REMOTE_ENCODED_BYTES,
};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

pub(super) async fn serve(
    store: SqlTaskStore,
    mut manager: PluginManager,
    directory: &Path,
    host: u32,
) {
    manager
        .register(
            TaskPlugin::new(settings())
                .with_storage(Arc::new(store))
                .with_adapter(Arc::new(ReceiverOnly)),
        )
        .unwrap();
    manager.boot().await.unwrap();
    let service = manager.app_state().get::<TaskService>().unwrap();
    service.register_normal::<ProcessTask>().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    std::fs::write(
        directory.join(format!("{host}.addr")),
        listener.local_addr().unwrap().to_string(),
    )
    .unwrap();
    std::fs::write(directory.join(format!("{host}.ready")), b"ready").unwrap();
    loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let wire = read_frame(&mut socket).await.unwrap();
        let reply = service.accept_remote_execution(wire).await.unwrap();
        if let Err(error) = write_frame(&mut socket, &reply).await {
            assert!(matches!(
                error.kind(),
                std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset
            ));
        }
    }
}

async fn read_frame(socket: &mut TcpStream) -> std::io::Result<Bytes> {
    let length = socket.read_u32().await? as usize;
    assert!(length <= MAX_REMOTE_ENCODED_BYTES);
    let mut wire = vec![0; length];
    socket.read_exact(&mut wire).await?;
    Ok(wire.into())
}

async fn write_frame(socket: &mut TcpStream, wire: &[u8]) -> std::io::Result<()> {
    socket.write_u32(wire.len() as u32).await?;
    socket.write_all(wire).await
}

struct Forward(SocketAddr);

impl TaskRouteAdapter for Forward {
    fn route(&self, _: Option<&TaskAffinity>) -> TaskRoute {
        TaskRoute::Affine
    }
    fn execute_remote(
        &self,
        wire: Bytes,
        _: Duration,
        _: Option<TaskAffinity>,
    ) -> RemoteExecuteFuture {
        let address = self.0;
        Box::pin(async move {
            let mut socket = TcpStream::connect(address)
                .await
                .map_err(|_| RemoteExecuteError::NotAttempted)?;
            write_frame(&mut socket, &wire)
                .await
                .map_err(|_| RemoteExecuteError::Indeterminate)?;
            read_frame(&mut socket)
                .await
                .map_err(|_| RemoteExecuteError::Indeterminate)
        })
    }
}

#[tokio::test]
async fn a_paused_remote_executor_cannot_resume_an_expired_coordinator_lease() {
    let fixture = DatabaseFixture::new().await;
    let directory = tempfile::tempdir().unwrap();
    let mut remote = Worker::start_remote(&fixture, directory.path(), 2).await;
    let address = std::fs::read_to_string(directory.path().join("2.addr"))
        .unwrap()
        .parse()
        .unwrap();
    let mut coordinator = PluginHarness::new()
        .state(HostState {
            host: 1,
            log: directory.path().join("1.log"),
        })
        .plugin(
            TaskPlugin::new(settings())
                .with_storage(Arc::new(fixture.store.clone()))
                .with_adapter(Arc::new(Forward(address))),
        )
        .boot()
        .await
        .unwrap();
    let service = coordinator.require_state::<TaskService>().unwrap();
    service.register_normal::<ProcessTask>().unwrap();
    let task = service
        .submit(
            ProcessTask { delay_millis: 700 },
            kxed_task::InstanceTrigger::Now,
            options().with_affinity(TaskAffinity::new("room", &b"one"[..]).unwrap()),
        )
        .await
        .unwrap();
    until(|| remote.log().contains(&format!("started:{}", task.id()))).await;
    remote.pause(&fixture).await;
    service.shutdown().await.unwrap();
    let recovered = Worker::start(&fixture, directory.path(), 3).await;
    assert_eq!(
        tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&task))
            .await
            .unwrap()
            .unwrap()
            .as_ref(),
        &TaskOutcome::Succeeded(3)
    );
    tokio::time::sleep(settings().storage_lease_duration).await;
    remote.signal("-CONT");
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(remote.child.try_wait().unwrap().is_none());
    assert!(!remote.log().contains("finished:"));
    assert!(recovered.log().contains(&format!("finished:{}", task.id())));
    assert!(!directory.path().join("1.log").exists());
    crate::support::assert_stopped_service_reported(coordinator.shutdown().await);
}
