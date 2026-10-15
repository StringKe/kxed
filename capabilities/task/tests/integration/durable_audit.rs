//! 服务层与 TaskPlugin 把哪个操作者交给存储：取消、Cron 注册与取消、linked 取消经 `TaskService`
//! 写入审计列，`[audit]` 经 TaskPlugin 决定审计 id 列类型。存储层自身的写入规则由 `storage_sql` 覆盖。

use crate::support;

use kxed_core::audit::{within_actor, Actor, ActorIdKind};
use kxed_core::plugin::PluginManager;
use kxed_core::ConfigLoader;
use kxed_task::storage::{CronStore, SqlTaskStore, SqlTaskStoreConfig, TaskStore, TaskStoreError};
use kxed_task::{
    CancelOutcome, CancellationToken, CronCancelOutcome, CronSchedule, TaskOutcome, TaskPlugin,
    TaskService, TaskSubmitError,
};
use sea_orm::sea_query::{Expr, ExprTrait, Query};
use sea_orm::ConnectionTrait;
use std::future::IntoFuture;
use std::time::Duration;
use support::actor::{admin, WhoRuns};
use support::durable::{connect, durable, settings, settled, sqlite_url, Durable};

const TASKS: &str = "kxed_task_records";
const SCHEDULES: &str = "kxed_cron_schedules";

type By = (i64, String);

#[derive(Debug, PartialEq)]
struct Recorded {
    created_by: By,
    updated_by: By,
    deleted_by: (Option<i64>, Option<String>),
}

fn by(id: i64, actor_type: &str) -> By {
    (id, actor_type.to_owned())
}

fn operator() -> Actor {
    Actor::new("operator", "7").unwrap()
}

async fn recorded(durable: &Durable, table: &'static str, id: String) -> Recorded {
    let query = Query::select()
        .columns([
            "created_by_id",
            "created_by_type",
            "updated_by_id",
            "updated_by_type",
            "deleted_by_id",
            "deleted_by_type",
        ])
        .from(table)
        .and_where(Expr::col("namespace").eq(durable.namespace.clone()))
        .and_where(Expr::col("id").eq(id))
        .to_owned();
    let row = durable.database.query_one(&query).await.unwrap().unwrap();
    Recorded {
        created_by: (
            row.try_get("", "created_by_id").unwrap(),
            row.try_get("", "created_by_type").unwrap(),
        ),
        updated_by: (
            row.try_get("", "updated_by_id").unwrap(),
            row.try_get("", "updated_by_type").unwrap(),
        ),
        deleted_by: (
            row.try_get("", "deleted_by_id").unwrap(),
            row.try_get("", "deleted_by_type").unwrap(),
        ),
    }
}

/// 把 updated_by_* 改成探针值，之后读到的更新者只可能来自被测写入。
async fn probe(durable: &Durable, table: &'static str, id: String) {
    let statement = Query::update()
        .table(table)
        .value("updated_by_id", 1_i64)
        .value("updated_by_type", "probe")
        .and_where(Expr::col("namespace").eq(durable.namespace.clone()))
        .and_where(Expr::col("id").eq(id))
        .to_owned();
    let result = durable.database.execute(&statement).await.unwrap();
    assert_eq!(result.rows_affected(), 1);
}

#[tokio::test]
async fn cancelling_a_handle_records_the_calling_actor_rather_than_the_submitter() {
    let durable = durable().await;
    let handle = within_actor(
        admin(),
        durable
            .service
            .submit(WhoRuns)
            .max_result(1_024)
            .after(Duration::from_secs(60))
            .into_future(),
    )
    .await
    .unwrap();

    let cancelled = within_actor(operator(), handle.cancel()).await.unwrap();

    assert_eq!(cancelled, CancelOutcome::Cancelled);
    assert_eq!(
        recorded(&durable, TASKS, handle.id().to_string()).await,
        Recorded {
            created_by: by(42, "admin"),
            updated_by: by(7, "operator"),
            deleted_by: (None, None),
        }
    );
    durable.service.shutdown().await.unwrap();
}

#[tokio::test]
async fn registering_and_cancelling_a_cron_record_each_caller() {
    let durable = durable().await;
    let yearly = CronSchedule::parse("0 0 0 1 1 * *").unwrap();
    let schedule = within_actor(admin(), durable.service.schedule_cron(yearly, WhoRuns))
        .await
        .unwrap();
    let key = schedule.id().to_string();

    let registered = durable
        .store
        .get_cron(schedule.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(registered.admission.actor, admin());
    assert_eq!(
        recorded(&durable, SCHEDULES, key.clone()).await,
        Recorded {
            created_by: by(42, "admin"),
            updated_by: by(42, "admin"),
            deleted_by: (None, None),
        }
    );

    let cancelled = within_actor(operator(), schedule.cancel()).await.unwrap();

    assert_eq!(cancelled, CronCancelOutcome::Cancelled);
    assert_eq!(
        recorded(&durable, SCHEDULES, key).await,
        Recorded {
            created_by: by(42, "admin"),
            updated_by: by(7, "operator"),
            deleted_by: (Some(7), Some("operator".to_owned())),
        }
    );
    durable.service.shutdown().await.unwrap();
}

/// linked 取消在后台 `scheduler` 作用域里执行，写下的更新者必须是接纳时冻结的提交者。
#[tokio::test]
async fn a_linked_cancellation_records_the_submitter_frozen_at_admission() {
    let durable = durable().await;
    let token = CancellationToken::new();
    let handle = within_actor(
        admin(),
        durable
            .service
            .submit(WhoRuns)
            .max_result(1_024)
            .cancellation(token.clone())
            .after(Duration::from_secs(60))
            .into_future(),
    )
    .await
    .unwrap();
    let key = handle.id().to_string();
    probe(&durable, TASKS, key.clone()).await;

    within_actor(operator(), async { token.cancel() }).await;

    assert_eq!(
        settled(&handle).await.unwrap().as_ref(),
        &TaskOutcome::Cancelled
    );
    assert_eq!(
        recorded(&durable, TASKS, key).await,
        Recorded {
            created_by: by(42, "admin"),
            updated_by: by(42, "admin"),
            deleted_by: (None, None),
        }
    );
    durable.service.shutdown().await.unwrap();
}

const PLUGIN_NAMESPACE: &str = "plugin";

/// `SqlTaskStoreConfig.actor_id` 保持默认 BIGINT，审计 id 列类型只能来自 TaskPlugin 读到的 `[audit]`。
async fn plugin_with_audit(url: &str, actor_id_type: &str) -> PluginManager {
    let config = ConfigLoader::testing()
        .with_override("audit.actor_id_type", actor_id_type)
        .unwrap()
        .load()
        .unwrap();
    let storage = SqlTaskStoreConfig {
        url: url.to_owned().into(),
        namespace: PLUGIN_NAMESPACE.to_owned(),
        ..Default::default()
    };
    let mut manager = PluginManager::new();
    manager.provide_framework_state(config).unwrap();
    manager
        .register(TaskPlugin::new(settings()).with_sql_storage(storage))
        .unwrap();
    manager.build().unwrap();
    manager.start().await.unwrap();
    let service = manager.app_state().require::<TaskService>().unwrap();
    service.register_normal::<WhoRuns>().unwrap();
    manager.ready().await.unwrap();
    manager
}

async fn submit_as(
    manager: &PluginManager,
    actor: Actor,
) -> Result<kxed_task::TaskId, TaskSubmitError> {
    let service = manager.app_state().require::<TaskService>().unwrap();
    let submitted = service
        .submit(WhoRuns)
        .max_result(1_024)
        .after(Duration::from_secs(60));
    within_actor(actor, submitted.into_future())
        .await
        .map(|handle| handle.id())
}

#[tokio::test]
async fn task_plugin_types_the_actor_id_columns_from_the_audit_config() {
    let alice = Actor::new("admin", "alice").unwrap();

    let varchar = tempfile::tempdir().unwrap();
    let url = sqlite_url(&varchar);
    let mut manager = plugin_with_audit(&url, "varchar").await;
    let id = submit_as(&manager, alice.clone()).await.unwrap();
    let reader = SqlTaskStore::new(
        connect(&url).await,
        PLUGIN_NAMESPACE,
        ActorIdKind::Varchar(64),
    )
    .await
    .unwrap();
    let stored = reader.get(id).await.unwrap().unwrap();
    assert_eq!(stored.admission.actor, alice);
    manager.shutdown().await.unwrap();

    let bigint = tempfile::tempdir().unwrap();
    let mut manager = plugin_with_audit(&sqlite_url(&bigint), "bigint").await;
    assert_eq!(
        submit_as(&manager, alice).await,
        Err(TaskSubmitError::Storage(TaskStoreError::InvalidRecord))
    );
    manager.shutdown().await.unwrap();
}
