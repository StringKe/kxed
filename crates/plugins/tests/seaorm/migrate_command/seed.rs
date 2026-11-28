//! `db seed` 与 `migrate refresh|fresh --seed`：seeder 按登记顺序在一个写事务里执行，失败不留数据，服务进程启动不执行。

use super::reset::{count, execute};
use super::{boot, call, database_url, migrating, registration, rows, tables, up, NOTES, TAGS};
use kxed_core::command::{Output, ParsedArgs};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_plugins::seaorm::sea_orm::ConnectionTrait;
use kxed_plugins::seaorm::{DatabaseCapability, Seed, Seeder, Seeders};

struct NoteSeeder;

impl Seeder for NoteSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        db.execute_unprepared("INSERT INTO notes (id) VALUES (1)")
            .await?;
        Ok(())
    }
}

/// 上下文里能取到其他 state；两个 seeder 写在同一个事务里。
struct TagSeeder;

impl Seeder for TagSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        if seed.ctx().state::<DatabaseCapability>().is_none() {
            return Err(AppErr::internal("the seed context has no plugin state"));
        }
        let db = seed.db().await?;
        db.execute_unprepared("INSERT INTO tags (id) VALUES (1)")
            .await?;
        Ok(())
    }
}

struct FailingSeeder;

impl Seeder for FailingSeeder {
    async fn run(seed: &Seed<'_>) -> Result<(), AppErr> {
        let db = seed.db().await?;
        db.execute_unprepared("INSERT INTO tags (id) VALUES (2)")
            .await?;
        Err(AppErr::unprocessable("scripted seeder failure"))
    }
}

async fn with_seed(manager: &PluginManager, path: &[&str]) -> Result<Output, AppErr> {
    let mut parsed = ParsedArgs::new();
    parsed.set_flag("seed");
    let registration = registration(path);
    let command = (registration.parse)(&parsed).expect("arguments parse");
    let ctx = AppCtx::new(manager.app_state());
    (registration.check)(&*command, &ctx).await?;
    (registration.run)(command, ctx).await
}

fn step(action: &str, name: &str) -> Vec<String> {
    vec![action.to_owned(), name.to_owned()]
}

#[tokio::test]
async fn db_seed_runs_in_registration_order_and_class_selects_one() {
    let directory = tempfile::tempdir().unwrap();
    let plugin = migrating().seed::<NoteSeeder>().seed::<TagSeeder>();
    let mut manager = boot(&database_url(&directory), plugin, true).await;
    up(&manager, &[]).await;

    let seeded = call(&manager, &["db", "seed"], &[]).await.unwrap();
    assert_eq!(
        rows(seeded),
        vec![vec!["NoteSeeder".to_owned()], vec!["TagSeeder".to_owned()]]
    );
    assert_eq!(
        (
            count(&manager, "notes").await,
            count(&manager, "tags").await
        ),
        (1, 1)
    );

    call(&manager, &["migrate", "fresh"], &[]).await.unwrap();
    let only = [("class", "TagSeeder")];
    let one = call(&manager, &["db", "seed"], &only).await.unwrap();
    assert_eq!(rows(one), vec![vec!["TagSeeder".to_owned()]]);
    assert_eq!(
        (
            count(&manager, "notes").await,
            count(&manager, "tags").await
        ),
        (0, 1)
    );

    let unknown = call(&manager, &["db", "seed"], &[("class", "Missing")])
        .await
        .unwrap_err();
    assert_eq!(unknown.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(unknown.code(), Some("seeder_not_found"));
    let message = unknown.to_string();
    assert!(message.contains("NoteSeeder, TagSeeder"), "{message}");
    manager.shutdown().await.unwrap();
}

/// 第二个 seeder 失败：第一个写的行与它自己写的行一起回滚，第三个不执行。
#[tokio::test]
async fn a_failing_seeder_leaves_nothing_behind() {
    let directory = tempfile::tempdir().unwrap();
    let plugin = migrating()
        .seed::<NoteSeeder>()
        .seed::<FailingSeeder>()
        .seed::<TagSeeder>();
    let mut manager = boot(&database_url(&directory), plugin, true).await;
    up(&manager, &[]).await;

    let error = call(&manager, &["db", "seed"], &[]).await.unwrap_err();
    assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
    assert!(error.to_string().contains("scripted seeder failure"));
    assert_eq!(
        (
            count(&manager, "notes").await,
            count(&manager, "tags").await
        ),
        (0, 0)
    );

    // 迁移已经落库，seeder 的失败不把它抹掉：完成的步骤照常列出，错误随后。
    let output = with_seed(&manager, &["migrate", "fresh"]).await.unwrap();
    assert!(output.is_failed());
    let failure = output.error().expect("the seeder error").to_string();
    assert!(failure.contains("scripted seeder failure"), "{failure}");
    match output.body() {
        Output::Table(table) => assert_eq!(table.rows().len(), 2),
        other => panic!("expected a table, got {other:?}"),
    }
    assert_eq!(count(&manager, "tags").await, 0);
    manager.shutdown().await.unwrap();
}

#[tokio::test]
async fn fresh_and_refresh_seed_after_migrating() {
    let directory = tempfile::tempdir().unwrap();
    let plugin = migrating().seed::<NoteSeeder>();
    let mut manager = boot(&database_url(&directory), plugin, true).await;
    up(&manager, &[]).await;
    execute(&manager, "INSERT INTO notes (id) VALUES (9)").await;

    let fresh = with_seed(&manager, &["migrate", "fresh"]).await.unwrap();
    assert_eq!(
        rows(fresh),
        vec![
            step("migrated", NOTES),
            step("migrated", TAGS),
            step("seeded", "NoteSeeder"),
        ]
    );
    assert_eq!(count(&manager, "notes").await, 1);

    let refreshed = with_seed(&manager, &["migrate", "refresh"]).await.unwrap();
    assert_eq!(rows(refreshed).last(), Some(&step("seeded", "NoteSeeder")));
    assert_eq!(count(&manager, "notes").await, 1);
    manager.shutdown().await.unwrap();
}

/// 没有登记 seeder：`db seed` 与 `--seed` 都在 `check` 阶段拒绝，`fresh --seed` 不会先把表删掉。内存库以 503 拒绝。
#[tokio::test]
async fn seeding_needs_a_registered_seeder_and_a_shared_database() {
    let directory = tempfile::tempdir().unwrap();
    let mut manager = boot(&database_url(&directory), migrating(), true).await;
    up(&manager, &[]).await;
    execute(&manager, "INSERT INTO notes (id) VALUES (1)").await;
    let plain = call(&manager, &["db", "seed"], &[]).await.unwrap_err();
    let fresh = with_seed(&manager, &["migrate", "fresh"])
        .await
        .unwrap_err();
    for error in [plain, fresh] {
        assert_eq!(error.status(), StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(error.code(), Some("seeder_not_registered"));
        assert!(error.to_string().contains("SeaOrmPlugin has no seeder"));
    }
    assert_eq!(count(&manager, "notes").await, 1);
    manager.shutdown().await.unwrap();

    let plugin = migrating().seed::<NoteSeeder>();
    let mut memory = boot("sqlite::memory:", plugin, true).await;
    let local = call(&memory, &["db", "seed"], &[]).await.unwrap_err();
    assert_eq!(local.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(local.to_string().contains("process-local"), "{local}");
    memory.shutdown().await.unwrap();
}

/// 服务进程启动只迁移；登记的 seeder 作为 state 发布，代码里经 `Seeders::run` 执行与命令是同一条路径。
#[tokio::test]
async fn a_serving_process_migrates_but_does_not_seed() {
    let directory = tempfile::tempdir().unwrap();
    let plugin = migrating().seed::<NoteSeeder>();
    let mut manager = boot(&database_url(&directory), plugin, false).await;
    assert_eq!(tables(&manager, "notes").await, 1);
    assert_eq!(count(&manager, "notes").await, 0);

    let seeders = manager.app_state().get::<Seeders>().unwrap();
    assert_eq!(seeders.names(), ["NoteSeeder"]);
    let ctx = AppCtx::new(manager.app_state());
    assert_eq!(seeders.run(&ctx, None).await.unwrap(), ["NoteSeeder"]);
    assert_eq!(count(&manager, "notes").await, 1);
    manager.shutdown().await.unwrap();
}
