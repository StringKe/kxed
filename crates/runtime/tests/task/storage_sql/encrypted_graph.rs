//! 加密的 MapReduce：mapper 结束时写进 `checkpoint_graph_map` 的 reducer 状态与 child 的输入在存储里都是密文，reduce 照常读回。

use super::encrypted::{first_key, sealed, SealedProbe, SECRET};
use super::service_support::{settled, until_async};
use super::support::DatabaseFixture;
use kxed_runtime::task::{
    ChildKey, ChildOutcomeOf, MapCtx, MapReduceTask, ReduceCtx, TaskMode, TaskOutcome, TaskSpec,
};
use sea_orm::{ConnectionTrait, Statement};
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use tokio::sync::Semaphore;

static REDUCE: Semaphore = Semaphore::const_new(0);

#[derive(Serialize, Deserialize)]
struct SealedFold {
    secret: String,
    mapped: bool,
}

impl TaskSpec for SealedFold {
    type Output = String;
    type Error = String;
    const KEY: u64 = 44_392;
    const NAME: &'static str = "test.stored-sealed-fold";
    const MODE: TaskMode = TaskMode::MapReduce;
    const MAX_ENCODED_INPUT_BYTES: usize = 512;
    const MAX_ENCODED_RESULT_BYTES: usize = 512;
    const ENCRYPTED: bool = true;
}

impl MapReduceTask for SealedFold {
    type Child = SealedProbe;

    async fn map(&mut self, ctx: &MapCtx<SealedProbe>) -> Result<(), String> {
        self.mapped = true;
        let child = SealedProbe {
            secret: self.secret.clone(),
        };
        let key = ChildKey::new("only").map_err(|error| error.to_string())?;
        ctx.emit_child(key, child)
            .await
            .map_err(|error| error.to_string())?;
        ctx.seal().await.map_err(|error| error.to_string())
    }

    async fn reduce(self, ctx: &ReduceCtx<ChildOutcomeOf<SealedProbe>>) -> Result<String, String> {
        REDUCE
            .acquire()
            .await
            .map_err(|error| error.to_string())?
            .forget();
        let mut outputs = Vec::new();
        while let Some(child) = ctx.next().await.map_err(|error| error.to_string())? {
            if let TaskOutcome::Succeeded(output) = child.outcome.as_ref() {
                outputs.push(output.clone());
            }
        }
        Ok(format!(
            "{}:{}:{}",
            self.mapped,
            self.secret,
            outputs.join(",")
        ))
    }
}

/// 读出本用例 namespace 下某张表某一列的全部非空字节；真实库轮次里多个用例与历次运行共用同一个库。
async fn column(fixture: &DatabaseFixture, table: &str, name: &str) -> Vec<Vec<u8>> {
    let backend = fixture.database.get_database_backend();
    let sql = format!(
        "SELECT {name} FROM {table} WHERE namespace = '{}' AND {name} IS NOT NULL",
        fixture.namespace
    );
    let rows = fixture
        .database
        .query_all_raw(Statement::from_string(backend, sql))
        .await
        .unwrap();
    let mut values: Vec<Vec<u8>> = rows
        .iter()
        .filter_map(|row| row.try_get::<Option<Vec<u8>>>("", name).unwrap())
        .collect();
    values.sort();
    values
}

fn carries_secret(bytes: &[u8]) -> bool {
    bytes
        .windows(SECRET.len())
        .any(|window| window == SECRET.as_bytes())
}

/// 加密的 Cron 模板：重复登记同一份输入按明文认出同一个计划，不因密文不同而冲突；具名声明重复声明不改写模板。存储里只有密文。
#[tokio::test]
async fn encrypted_cron_templates_repeat_without_conflict_or_plaintext() {
    let fixture = DatabaseFixture::new().await;
    let host = sealed(Arc::new(fixture.store.clone()), first_key(), None).await;
    let hourly = || kxed_runtime::task::CronSchedule::parse("0 0 * * * *").unwrap();
    let probe = || SealedProbe {
        secret: SECRET.to_owned(),
    };
    let first = host.service.schedule_cron(hourly(), probe()).await.unwrap();
    let again = host.service.schedule_cron(hourly(), probe()).await.unwrap();
    assert_eq!(first.id(), again.id());
    let named = host.service.declare_cron("sealed", hourly(), probe());
    let named = named.await.unwrap();
    let templates = "kxed_cron_schedules";
    let before = column(&fixture, templates, "input").await;
    assert_eq!(before.len(), 2);
    let redeclared = host.service.declare_cron("sealed", hourly(), probe());
    assert_eq!(redeclared.await.unwrap().id(), named.id());
    assert_eq!(column(&fixture, templates, "input").await, before);
    assert!(before.iter().all(|input| !carries_secret(input)));
    host.service.shutdown().await.unwrap();
}

/// reducer 等在信号量上时 mapper 状态已经落库：读原始字节断言没有明文，放行后 reduce 拿到解开的状态与 child 结果。
#[tokio::test]
async fn encrypted_reducer_state_and_children_are_stored_without_plaintext() {
    let fixture = DatabaseFixture::new().await;
    let host = sealed(Arc::new(fixture.store.clone()), first_key(), None).await;
    host.service.register_map_reduce::<SealedFold>().unwrap();
    let handle = host
        .service
        .submit(SealedFold {
            secret: SECRET.to_owned(),
            mapped: false,
        })
        .await
        .unwrap();
    let states = "kxed_task_graphs";
    until_async(async || !column(&fixture, states, "mapper_state").await.is_empty()).await;
    let checkpoints = column(&fixture, states, "mapper_state").await;
    assert!(checkpoints.iter().all(|state| !carries_secret(state)));
    let inputs = column(&fixture, "kxed_task_records", "input").await;
    assert!(inputs.len() >= 2);
    assert!(inputs.iter().all(|input| !carries_secret(input)));
    REDUCE.add_permits(1);
    let outcome = tokio::time::timeout(kxed_core::testing::EVENT_LIMIT, settled(&handle))
        .await
        .expect("the encrypted MapReduce settles")
        .unwrap();
    let expected = format!("true:{SECRET}:{SECRET}");
    assert_eq!(outcome.as_ref(), &TaskOutcome::Succeeded(expected));
    host.service.shutdown().await.unwrap();
}
