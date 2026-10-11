//! `#[kxed::main]` 把构建时刻记成缺省 Cron 代次。代次是进程级状态，独立成一个测试二进制，
//! 不影响其他以 `App::start` 直接启动（代次为 0）的用例。

use kxed::app::Running;
use kxed::prelude::*;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

static DIRECTORY: OnceLock<PathBuf> = OnceLock::new();
static OLD_GENERATION: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize)]
struct Digest;

#[task(max_input = 64, max_result = 64)]
impl NormalTask for Digest {
    async fn run(self, _: &TaskCtx) -> Result<(), String> {
        Ok(())
    }
}

fn hourly() -> CronSchedule {
    CronSchedule::parse("0 0 * * * * *").unwrap()
}

fn storage(generation: u64) -> ConfigLoader {
    let tasks = DIRECTORY.get().expect("directory").join("tasks.sqlite");
    let mut loader = ConfigLoader::testing()
        .with_override(
            "tasks.storage.url",
            format!("sqlite://{}?mode=rwc", tasks.display()),
        )
        .unwrap()
        .with_override("tasks.cron.generation", generation.to_string())
        .unwrap();
    for key in [
        "fabric.cluster.bind",
        "fabric.gossip.bind",
        "server.http.bind",
        "server.tcp.bind",
        "server.udp.bind",
    ] {
        loader = loader.with_override(key, "127.0.0.1:0").unwrap();
    }
    loader
}

async fn names(running: &Running) -> Vec<Option<String>> {
    let mut names: Vec<_> = running
        .app()
        .cron_schedules::<Digest>(None, 256)
        .await
        .unwrap()
        .into_iter()
        .map(|schedule| schedule.name)
        .collect();
    names.sort();
    names
}

/// 新版本：配置不写代次，取 `#[kxed::main]` 记下的构建时刻，并新加 `weekly`。
#[kxed::main]
async fn new_release() -> kxed::Result<()> {
    let running = App::new()
        .config(storage(0))
        .cron(hourly(), Digest)
        .cron_named("weekly", hourly(), Digest)
        .start()
        .await?;
    *SEEN.lock().unwrap() = names(&running).await;
    running.shutdown().await
}

/// 旧版本只声明 `Digest`，代次由配置给出。
#[kxed::main]
async fn old_release() -> kxed::Result<()> {
    let running = App::new()
        .config(storage(OLD_GENERATION.load(Ordering::Relaxed)))
        .cron(hourly(), Digest)
        .start()
        .await?;
    *SEEN.lock().unwrap() = names(&running).await;
    running.shutdown().await
}

/// `#[kxed::main]` 只返回退出码，各版本看到的计划名经这里带回测试。
static SEEN: Mutex<Vec<Option<String>>> = Mutex::new(Vec::new());

fn release(main: fn() -> std::process::ExitCode) -> Vec<Option<String>> {
    assert_eq!(main(), std::process::ExitCode::SUCCESS);
    std::mem::take(&mut *SEEN.lock().unwrap())
}

/// 构建时刻代次让旧代次进程撤不掉新版本加的计划；回退时给旧产物配高于构建时刻的代次，同一份旧声明把它撤掉，
/// 证明前一步没有撤是因为代次，而不是对账没有运行。
#[test]
fn main_records_the_build_time_as_the_cron_generation() {
    let directory = tempfile::tempdir().unwrap();
    DIRECTORY.set(directory.path().to_owned()).unwrap();
    let both = vec![Some("Digest".to_owned()), Some("weekly".to_owned())];
    assert_eq!(release(new_release), both);

    OLD_GENERATION.store(1, Ordering::Relaxed);
    assert_eq!(
        release(old_release),
        both,
        "generation 1 must not retire a plan declared under the build-time generation"
    );

    OLD_GENERATION.store(u64::MAX, Ordering::Relaxed);
    assert_eq!(release(old_release), vec![Some("Digest".to_owned())]);
    drop(directory);
}
