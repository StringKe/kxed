use kxed_core::command::CommandProcess;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{
    InboxRefreshFuture, InstalledUserPush, UserNotice, UserPush, UserPushFuture,
};
pub use kxed_core::testing::EVENT_LIMIT;
use kxed_core::testing::{PluginHarness, RunningPluginHarness};
use kxed_core::{PushError, Reject, Uid};
use kxed_plugins::notify::{Channels, Notification, NotifyPlugin, NotifyStore, Recipient};
use kxed_plugins::seaorm::sea_orm::sea_query::{Alias, DynIden, IntoIden};
use kxed_plugins::seaorm::sea_orm::{ConnectionTrait, Database, Statement};
use kxed_plugins::seaorm::sea_orm_migration::async_trait::async_trait;
use kxed_plugins::seaorm::sea_orm_migration::{MigrationTrait, MigratorTrait};
use kxed_plugins::seaorm::{MigrationLock, SeaOrmMigrations, SeaOrmPlugin};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tempfile::TempDir;
use tokio::sync::Semaphore;

/// 默认 guard `user` 下的登录用户。
pub fn user(subject: &str) -> Recipient {
    Recipient::user_of(kxed_core::GuardName::new("user").unwrap(), subject)
}

pub async fn until_async(what: &str, mut ready: impl AsyncFnMut() -> bool) {
    tokio::time::timeout(EVENT_LIMIT, async {
        while !ready().await {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

pub struct Migrator;

/// 真实库轮次与其他 crate 的测试共用一个库：独立的迁移记录表让回滚与重建只看到本 crate 的迁移。
#[async_trait]
impl MigratorTrait for Migrator {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        NotifyStore::migrations()
    }

    fn migration_table_name() -> DynIden {
        Alias::new("kxed_notify_test_migrations").into_iden()
    }
}

/// 一条通知的在线推送怎样回应。脚本用完后按 `always` 回应，缺省是送达。
#[derive(Clone, Copy, Debug)]
pub enum Reply {
    Delivered,
    Offline,
    Unconfirmed,
    Reject(Reject),
    /// 等到 [`FakePush::release`] 才送达。
    Hold,
}

#[derive(Clone)]
pub struct FakePush {
    inner: Arc<Inner>,
}

struct Inner {
    seen: Mutex<Vec<(String, UserNotice)>>,
    refreshed: Mutex<Vec<(String, String)>>,
    script: Mutex<VecDeque<Reply>>,
    always: Mutex<Reply>,
    gate: Semaphore,
}

impl Default for FakePush {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePush {
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Inner {
                seen: Mutex::new(Vec::new()),
                refreshed: Mutex::new(Vec::new()),
                script: Mutex::new(VecDeque::new()),
                always: Mutex::new(Reply::Delivered),
                gate: Semaphore::new(0),
            }),
        }
    }

    pub fn installed(&self) -> InstalledUserPush {
        InstalledUserPush::new(Arc::new(self.clone()))
    }

    pub fn then(&self, reply: Reply) -> &Self {
        self.inner.script.lock().unwrap().push_back(reply);
        self
    }

    pub fn always(&self, reply: Reply) {
        *self.inner.always.lock().unwrap() = reply;
    }

    pub fn release(&self) {
        self.inner.gate.add_permits(1);
    }

    /// 按到达顺序的 `(uid, notice)`。
    pub fn seen(&self) -> Vec<(String, UserNotice)> {
        self.inner.seen.lock().unwrap().clone()
    }

    /// 按到达顺序的 `(uid, 通知 id)`：只写了站内信的通知提交后请求刷新的收件人。
    pub fn refreshed(&self) -> Vec<(String, String)> {
        self.inner.refreshed.lock().unwrap().clone()
    }
}

impl UserPush for FakePush {
    fn push(&self, _state: &AppState, uid: Uid, notice: UserNotice) -> UserPushFuture {
        let uid = String::from_utf8_lossy(&uid.0).into_owned();
        self.inner.seen.lock().unwrap().push((uid, notice));
        let scripted = self.inner.script.lock().unwrap().pop_front();
        let reply = scripted.unwrap_or(*self.inner.always.lock().unwrap());
        let inner = self.inner.clone();
        Box::pin(async move {
            match reply {
                Reply::Delivered => Ok(true),
                Reply::Offline => Ok(false),
                Reply::Unconfirmed => Err(PushError::Unconfirmed),
                Reply::Reject(reject) => Err(PushError::Rejected(reject)),
                Reply::Hold => {
                    inner.gate.acquire().await.unwrap().forget();
                    Ok(true)
                }
            }
        })
    }

    fn refresh_inbox(&self, _state: &AppState, uid: Uid, id: &str) -> InboxRefreshFuture {
        let uid = String::from_utf8_lossy(&uid.0).into_owned();
        self.inner
            .refreshed
            .lock()
            .unwrap()
            .push((uid, id.to_owned()));
        Box::pin(std::future::ready(()))
    }
}

/// 测试用的通知：通道组合由构造函数决定，两个通道的正文不同，便于分辨读到的是哪一份。
pub struct Paid {
    pub invoice: u64,
    pub via: Channels,
}

impl Paid {
    pub fn both(invoice: u64) -> Self {
        Self {
            invoice,
            via: Channels::new().database().push(),
        }
    }

    pub fn push(invoice: u64) -> Self {
        Self {
            invoice,
            via: Channels::new().push(),
        }
    }

    pub fn database(invoice: u64) -> Self {
        Self {
            invoice,
            via: Channels::new().database(),
        }
    }
}

impl Notification for Paid {
    const NAME: &'static str = "invoice_paid";

    fn via(&self, _to: &Recipient) -> Channels {
        self.via.clone()
    }

    fn to_database(&self) -> Value {
        json!({ "invoice": self.invoice })
    }

    fn to_push(&self) -> Value {
        json!({ "invoice": self.invoice, "toast": true })
    }
}

/// 临时目录里的一个 SQLite 文件库；目录随值释放。
pub struct TestDb {
    pub url: String,
    _dir: TempDir,
}

pub fn sqlite() -> TestDb {
    let dir = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        dir.path().join("notify.db").display()
    );
    TestDb { url, _dir: dir }
}

pub fn seaorm() -> SeaOrmPlugin {
    SeaOrmPlugin::new().migrate::<Migrator>(MigrationLock::new("kxed-notify-tests"))
}

fn harness(url: &str, push: &FakePush) -> PluginHarness {
    PluginHarness::new()
        .config_override("database.url", url)
        .config_override("notify.poll_interval", "10ms")
        .config_override("notify.max_backoff", "20ms")
        .state(push.installed())
        .plugin(seaorm())
        .plugin(NotifyPlugin::new())
}

/// 服务进程：启动时自动迁移，后台 relay 在运行。
pub fn serving(url: &str, push: &FakePush) -> PluginHarness {
    harness(url, push)
}

/// 命令进程：没有后台 relay，测试用 `NotifyRelay::run_once` 一轮一轮推进。
pub async fn manual(url: &str, push: &FakePush) -> RunningPluginHarness {
    manual_with(harness(url, push)).await
}

pub async fn manual_with(harness: PluginHarness) -> RunningPluginHarness {
    let running = harness.state(CommandProcess).boot().await.unwrap();
    let migrations = running.require_state::<SeaOrmMigrations>().unwrap();
    migrations.up(None).await.unwrap();
    running
}

/// outbox 各行的 `(lease_owner, attempts)`，按序号排列；另开连接读，服务停机后同样可用。
pub async fn outbox_rows(url: &str) -> Vec<(Option<String>, i32)> {
    let db = Database::connect(url).await.unwrap();
    let sql = format!(
        "SELECT lease_owner, attempts FROM {} ORDER BY id",
        kxed_plugins::notify::OUTBOX_TABLE
    );
    let rows = db
        .query_all_raw(Statement::from_string(db.get_database_backend(), sql))
        .await
        .unwrap();
    let rows = rows
        .iter()
        .map(|row| {
            (
                row.try_get_by_index::<Option<String>>(0).unwrap(),
                row.try_get_by_index::<i32>(1).unwrap(),
            )
        })
        .collect();
    db.close().await.unwrap();
    rows
}
