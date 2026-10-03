use kxed::plugin::{Plugin, PluginFuture, PluginReady};
use kxed::{
    task, App, NormalTask, RuntimeConfig, TaskContext, TaskFuture, TaskOptions, TaskService,
    TaskSubmitError,
};
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

#[task(mode = "normal", output = (), error = String, max_input = 64, max_result = 64, kind = 64_129)]
struct HealthTask;

impl NormalTask for HealthTask {
    fn run(self, _: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
}

async fn ready_status(address: SocketAddr) -> u16 {
    let mut stream = tokio::net::TcpStream::connect(address).await.unwrap();
    stream
        .write_all(b"GET /readyz HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n\r\n")
        .await
        .unwrap();
    let mut bytes = Vec::new();
    stream.read_to_end(&mut bytes).await.unwrap();
    String::from_utf8(bytes)
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

#[tokio::test]
async fn a_stopped_task_service_cannot_leave_the_app_ready() {
    let running = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .start()
        .await
        .unwrap();
    let service = running.state::<TaskService>().unwrap();
    assert_eq!(ready_status(running.http).await, 200);
    let first = HealthTask
        .submit(&service, TaskOptions::new(64).unwrap())
        .await
        .unwrap();
    first.result().await.unwrap();
    service.shutdown().await.unwrap();
    let closed = matches!(
        HealthTask
            .submit(&service, TaskOptions::new(64).unwrap())
            .await,
        Err(TaskSubmitError::Closed)
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    let status = loop {
        let status = ready_status(running.http).await;
        if status == 503 || tokio::time::Instant::now() >= deadline {
            break status;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    };
    let failures = tokio::time::timeout(Duration::from_secs(2), running.terminal_failure())
        .await
        .expect("a stopped Task service is a terminal plugin failure");
    let shutdown = running.shutdown().await;
    assert!(closed, "the Task execution surface must already be closed");
    assert!(
        !failures.is_empty(),
        "terminal_failure must report the failed plugin"
    );
    assert_eq!(
        status, 503,
        "App still advertised readiness after its Task service stopped; shutdown={shutdown:?}"
    );
    assert!(
        shutdown.is_err(),
        "the unexpected Task shutdown must be reported by App cleanup"
    );
}

struct StopTaskAfterReady;

impl Plugin for StopTaskAfterReady {
    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            let service = ctx.require_state::<TaskService>()?;
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                let _ = service.shutdown().await;
            });
            Ok(())
        })
    }
}

#[tokio::test]
async fn app_run_exits_with_an_error_after_a_plugin_fails_terminally() {
    let run = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .plugin(StopTaskAfterReady)
        .run();
    let result = tokio::time::timeout(Duration::from_secs(10), run)
        .await
        .expect("App::run must stop instead of serving 503 forever");
    let error = result.expect_err("a terminal plugin failure must fail the process");
    assert!(
        error.to_string().contains("plugin failed terminally"),
        "{error}"
    );
}

struct StopTaskDuringReady;

impl Plugin for StopTaskDuringReady {
    fn ready<'a>(&'a mut self, ctx: PluginReady) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.require_state::<TaskService>()?
                .shutdown()
                .await
                .map_err(|error| error.to_string().into())
        })
    }
}

#[tokio::test]
async fn app_start_rejects_a_task_scheduler_that_stopped_before_activation() {
    let result = App::new()
        .runtime_config(RuntimeConfig::ephemeral().unwrap())
        .plugin(StopTaskDuringReady)
        .start()
        .await;
    if let Ok(running) = result {
        let shutdown = running.shutdown().await;
        panic!("App started with its Task scheduler already stopped; shutdown={shutdown:?}");
    }
}
