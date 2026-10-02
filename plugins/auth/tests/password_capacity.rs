//! 进程级 blocking 队列由整个进程共享，填满它会拖垮同进程里并行的其他验证，所以单独成一个测试进程。

use argon2::{Argon2, PasswordHasher as _};
use kxed_core::plugin::{Plugin, PluginFuture, PluginManager, PluginStart, PluginTasks};
use kxed_core::{ConfigLoader, SecretString};
use kxed_plugin_auth::{AuthPlugin, PasswordVerifier, PasswordVerifyError};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const MANAGED_TASK_CAPACITY: usize = 1024;

struct Scope;

impl Plugin for Scope {
    fn start<'a>(&'a mut self, ctx: PluginStart) -> PluginFuture<'a> {
        Box::pin(async move {
            ctx.provide(ctx.tasks()?)?;
            Ok(())
        })
    }
}

async fn scoped_tasks() -> (PluginManager, Arc<PluginTasks>) {
    let mut manager = PluginManager::new();
    manager.register(Scope).unwrap();
    manager.boot().await.unwrap();
    let tasks = manager.app_state().require::<PluginTasks>().unwrap();
    (manager, tasks)
}

type Gate = Arc<(Mutex<bool>, Condvar)>;

/// 与 kxed-core 进程级 blocking 池的 worker 数取法一致。
fn blocking_workers() -> usize {
    std::thread::available_parallelism()
        .map_or(1, usize::from)
        .clamp(1, 32)
}

fn hold(gate: Gate, started: Arc<AtomicUsize>) -> impl FnOnce() + Send + 'static {
    move || {
        started.fetch_add(1, Ordering::SeqCst);
        let (open, opened) = &*gate;
        let mut open = open.lock().unwrap();
        while !*open {
            open = opened.wait(open).unwrap();
        }
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_full_process_blocking_queue_reports_busy_and_recovers() {
    let mut manager = PluginManager::new();
    manager
        .provide_framework_state(ConfigLoader::testing().load().unwrap())
        .unwrap();
    manager.register(AuthPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    let verifier = manager.app_state().require::<PasswordVerifier>().unwrap();
    let hash = Argon2::default()
        .hash_password(b"correct horse")
        .unwrap()
        .to_string();

    let (_first_manager, first) = scoped_tasks().await;
    let (_second_manager, second) = scoped_tasks().await;
    let gate: Gate = Arc::new((Mutex::new(false), Condvar::new()));
    let started = Arc::new(AtomicUsize::new(0));
    let mut held = (0..MANAGED_TASK_CAPACITY)
        .map(|id| {
            first
                .spawn_blocking(format!("held-{id}"), hold(gate.clone(), started.clone()))
                .unwrap()
        })
        .collect::<Vec<_>>();
    // 每个 worker 都已取走一个任务并停在闸门上之后，队列不会再腾出空位，「已满」才是稳定状态。
    let workers = blocking_workers();
    tokio::time::timeout(Duration::from_secs(10), async {
        while started.load(Ordering::SeqCst) < workers {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("every blocking worker picks up a held task");
    let mut queue_full = false;
    for id in 0..=32 {
        match second.spawn_blocking(
            format!("overflow-{id}"),
            hold(gate.clone(), started.clone()),
        ) {
            Ok(task) => held.push(task),
            Err(_) => {
                queue_full = true;
                break;
            }
        }
    }
    assert!(
        queue_full,
        "a full shared queue must reject within one worker pool of extra work"
    );

    assert_eq!(
        verifier
            .verify(SecretString::from("correct horse"), hash.clone())
            .await,
        Err(PasswordVerifyError::Busy)
    );

    *gate.0.lock().unwrap() = true;
    gate.1.notify_all();
    for task in held {
        tokio::time::timeout(Duration::from_secs(10), task)
            .await
            .unwrap()
            .unwrap();
    }
    assert_eq!(
        verifier
            .verify(SecretString::from("correct horse"), hash)
            .await,
        Ok(true)
    );
    manager.shutdown().await.unwrap();
}
