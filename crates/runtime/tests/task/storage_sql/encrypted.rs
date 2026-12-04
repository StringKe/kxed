//! `#[task(encrypted)]`（`TaskSpec::ENCRYPTED`）：存储中的输入与业务检查点为 `app.key` 派生密文；轮换 `app.key` 后，将轮换前密钥列入 `app.previous_keys` 即可解密既有记录。

use super::service_support::{settings, settled};
use super::support::DatabaseFixture;
use kxed_core::plugin::PluginManager;
use kxed_core::testing::EVENT_LIMIT;
use kxed_core::ConfigLoader;
use kxed_runtime::task::storage::TaskStore;
use kxed_runtime::task::{
    NormalTask, TaskCtx, TaskMode, TaskOutcome, TaskService, TaskSpec, TaskStatus,
};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Notify;

pub(super) const SECRET: &str = "plain-secret-marker-4271";

fn carries_secret(stored: &[u8]) -> bool {
    stored
        .windows(SECRET.len())
        .any(|window| window == SECRET.as_bytes())
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct SealedProbe {
    pub(super) secret: String,
}

impl TaskSpec for SealedProbe {
    type Output = String;
    type Error = String;
    const KEY: u64 = 44_391;
    const NAME: &'static str = "test.stored-sealed";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 512;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
    const ENCRYPTED: bool = true;
}

impl NormalTask for SealedProbe {
    async fn run(self, _context: &TaskCtx) -> Result<String, String> {
        Ok(self.secret)
    }
}

/// 固定高熵 64 字节测试主密钥的标准 base64（`app.key` 至少 64 字节）。
pub(super) fn first_key() -> String {
    "By1TdZ/F4w0nXXOVz+UDPUdts9X/BSNNZ73T9Q8lQ52H7dM1H0WjjefdMxVPpYP9xy1zVb+F480nfVO1j+XDHQ=="
        .to_owned()
}

fn second_key() -> String {
    "CCxQdJjE4Aw4XHCUyOQAPEhssNT4BCBMmLzQ9AgkQJyI7NA0GESgjPjcMBRIpID8yCxwVLiE4MwYfFC0iOTAHA=="
        .to_owned()
}

pub(super) struct Sealed {
    pub(super) service: TaskService,
    _manager: PluginManager,
}

pub(super) async fn sealed(
    store: Arc<dyn TaskStore>,
    key: String,
    previous: Option<String>,
) -> Sealed {
    let mut loader = ConfigLoader::testing()
        .with_override("app.key", key)
        .unwrap();
    if let Some(previous) = previous {
        loader = loader
            .with_override("app.previous_keys", [previous])
            .unwrap();
    }
    let mut manager = PluginManager::new();
    manager.provide(loader.load().unwrap()).unwrap();
    let service = TaskService::with_storage(settings(), manager.app_state(), store)
        .await
        .unwrap();
    service.register_normal::<SealedProbe>().unwrap();
    Sealed {
        service,
        _manager: manager,
    }
}

fn probe() -> SealedProbe {
    SealedProbe {
        secret: SECRET.to_owned(),
    }
}

/// 未到期的记录读出原始字节：里面没有输入的明文；到期执行时 handler 拿到的是原值。
#[tokio::test]
async fn encrypted_input_is_stored_without_its_plaintext() {
    let fixture = DatabaseFixture::new().await;
    let host = sealed(Arc::new(fixture.store.clone()), first_key(), None).await;
    let waiting = host
        .service
        .submit(probe())
        .after(Duration::from_secs(3_600))
        .await
        .unwrap();
    let stored = fixture.store.get(waiting.id()).await.unwrap().unwrap();
    assert!(
        !carries_secret(&stored.admission.input),
        "the stored input carries the plaintext"
    );
    let ran = host.service.submit(probe()).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&ran))
        .await
        .expect("the encrypted Task runs")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(SECRET.to_owned()));
    host.service.shutdown().await.unwrap();
}

/// 幂等指纹按明文算：同键重提同一份输入拿回同一条记录，每次密文不同也不报冲突。
#[tokio::test]
async fn encrypted_input_resubmitted_with_the_same_key_converges() {
    let fixture = DatabaseFixture::new().await;
    let host = sealed(Arc::new(fixture.store.clone()), first_key(), None).await;
    let submit = || host.service.submit(probe()).key("encrypted-retry");
    let first = submit().await.unwrap();
    let second = submit().await.unwrap();
    assert_eq!(first.id(), second.id());
    host.service.shutdown().await.unwrap();
}

/// 轮换前密钥写入的记录：新进程配置新 `app.key` 与 `app.previous_keys` 后照常解密执行。
#[tokio::test]
async fn encrypted_input_survives_app_key_rotation() {
    let fixture = DatabaseFixture::new().await;
    let before = sealed(Arc::new(fixture.store.clone()), first_key(), None).await;
    let handle = before
        .service
        .submit(probe())
        .after(Duration::from_secs(2))
        .await
        .unwrap();
    let id = handle.id();
    before.service.shutdown().await.unwrap();
    let pending = fixture.store.get(id).await.unwrap().unwrap();
    assert_eq!(
        pending.status,
        TaskStatus::Scheduled,
        "the record must still wait for the rotated process, or the rotation proves nothing"
    );
    let store = Arc::new(fixture.reconnect().await);
    let after = sealed(store, second_key(), Some(first_key())).await;
    let recovered = after.service.lookup_task::<SealedProbe>(id).await.unwrap();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&recovered))
        .await
        .expect("the record written under the previous key runs")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(SECRET.to_owned()));
    after.service.shutdown().await.unwrap();
}

static CHECKPOINTED: Notify = Notify::const_new();
static RELEASE: Notify = Notify::const_new();

/// 第一次运行把机密写进检查点，等测试看过存储后推迟自己；再领取时读回检查点作为结果。
#[derive(Clone, Serialize, Deserialize)]
struct SealedCheckpoint;

impl TaskSpec for SealedCheckpoint {
    type Output = String;
    type Error = String;
    const KEY: u64 = 44_396;
    const NAME: &'static str = "test.stored-sealed-checkpoint";
    const MODE: TaskMode = TaskMode::Normal;
    const MAX_ENCODED_INPUT_BYTES: usize = 512;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
    const ENCRYPTED: bool = true;
}

impl NormalTask for SealedCheckpoint {
    async fn run(self, ctx: &TaskCtx) -> Result<String, String> {
        let failed = |error: kxed_runtime::task::TaskControlError| error.to_string();
        if let Some(progress) = ctx.last_checkpoint::<String>().map_err(failed)? {
            return Ok(progress);
        }
        ctx.checkpoint(SECRET).await.map_err(failed)?;
        CHECKPOINTED.notify_one();
        RELEASE.notified().await;
        ctx.snooze_for(Duration::from_millis(1)).map_err(failed)?;
        Ok(String::new())
    }
}

/// 加密声明写下的检查点同样只以密文落库（写过进度的信封是格式 7）；推迟后再领取的 attempt 从存储读回并解开原值。
#[tokio::test]
async fn encrypted_checkpoint_is_stored_without_its_plaintext() {
    let fixture = DatabaseFixture::new().await;
    let host = sealed(Arc::new(fixture.store.clone()), first_key(), None).await;
    host.service.register_normal::<SealedCheckpoint>().unwrap();
    let handle = host.service.submit(SealedCheckpoint).await.unwrap();
    tokio::time::timeout(EVENT_LIMIT, CHECKPOINTED.notified())
        .await
        .expect("the handler writes its checkpoint");
    let stored = fixture.store.get(handle.id()).await.unwrap().unwrap();
    assert_eq!(stored.admission.input[0], 7, "the checkpoint is stored");
    assert!(
        !carries_secret(&stored.admission.input),
        "the stored checkpoint carries the plaintext"
    );
    RELEASE.notify_one();
    let outcome = tokio::time::timeout(EVENT_LIMIT, settled(&handle))
        .await
        .expect("the snoozed Task reruns from its checkpoint")
        .unwrap();
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(SECRET.to_owned()));
    host.service.shutdown().await.unwrap();
}
