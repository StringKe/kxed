//! 进程级 blocking 队列由整个进程共享，填满它会拖垮同进程里并行的其他验证，所以单独成一个测试进程。

use argon2::{Argon2, PasswordHasher as _};
use kxed_core::plugin::{Plugin, PluginFuture, PluginManager, PluginStart, PluginTasks};
use kxed_core::{ConfigLoader, SecretString};
use kxed_plugin_auth::{AuthPlugin, PasswordVerifier, PasswordVerifyError};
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

fn hold(gate: Gate) -> impl FnOnce() + Send + 'static {
    move || {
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
    let mut held = (0..MANAGED_TASK_CAPACITY)
        .map(|id| {
            first
                .spawn_blocking(format!("held-{id}"), hold(gate.clone()))
                .unwrap()
        })
        .collect::<Vec<_>>();
    let mut queue_full = false;
    for id in 0..=32 {
        match second.spawn_blocking(format!("overflow-{id}"), hold(gate.clone())) {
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
