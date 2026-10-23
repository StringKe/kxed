//! 读取与带版本的保存：未写过返回 Default，并发的一方 409 且存储不变，冲突后读到赢下的值，存储的形状变了时按缺省值补齐。

use crate::support::{command_process, serving, sqlite, Billing};
use kxed_core::testing::PluginHarness;
use kxed_core::AppErr;
use kxed_plugin_settings::{AppCtxSettings, SettingsField, SettingsGroup, MAX_SETTINGS_BYTES};
use serde::{Deserialize, Serialize};

fn code(error: &AppErr) -> (u16, Option<&str>) {
    (error.status().as_u16(), error.code())
}

fn with_days(trial_days: u32) -> Billing {
    Billing {
        trial_days,
        ..Billing::default()
    }
}

/// 重读间隔很长的服务进程：它的快照只在启动与自己保存后更新。
fn slow(url: &str) -> PluginHarness {
    serving(url).config_override("settings.refresh_interval", "10m")
}

#[tokio::test]
async fn an_unwritten_group_reads_its_default_at_version_zero() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let (billing, version) = running.app().settings::<Billing>().await.unwrap();
    assert_eq!((billing, version), (Billing::default(), 0));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn each_save_bumps_the_version_and_reads_back_at_once() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let app = running.app().clone();
    assert_eq!(app.save_settings(&with_days(30), 0).await.unwrap(), 1);
    assert_eq!(app.settings::<Billing>().await.unwrap(), (with_days(30), 1));
    assert_eq!(app.save_settings(&with_days(45), 1).await.unwrap(), 2);
    assert_eq!(app.settings::<Billing>().await.unwrap(), (with_days(45), 2));
    running.shutdown().await.unwrap();

    // 命令进程启动时不读表，第一次读取时读到服务进程保存的值。
    let mut command = command_process(&db.url).await;
    assert_eq!(
        command.app().settings::<Billing>().await.unwrap(),
        (with_days(45), 2)
    );
    command.shutdown().await.unwrap();
}

#[tokio::test]
async fn of_two_concurrent_saves_one_wins_and_the_other_is_a_409_that_changes_nothing() {
    let db = sqlite();
    let mut one = slow(&db.url).boot().await.unwrap();
    let mut two = slow(&db.url).boot().await.unwrap();
    let (first, second) = (one.app().clone(), two.app().clone());

    // 两个首次保存都带版本 0：主键只容一个插入。
    let (twenty, twenty_one) = (with_days(20), with_days(21));
    let (a, b) = tokio::join!(
        first.save_settings(&twenty, 0),
        second.save_settings(&twenty_one, 0)
    );
    let (winner, loser) = match (a, b) {
        (Ok(1), Err(error)) => (with_days(20), error),
        (Err(error), Ok(1)) => (with_days(21), error),
        other => panic!("exactly one first save wins: {other:?}"),
    };
    assert_eq!(code(&loser), (409, Some("settings_version_conflict")));
    assert_eq!(
        first.settings::<Billing>().await.unwrap(),
        (winner.clone(), 1)
    );
    assert_eq!(
        second.settings::<Billing>().await.unwrap(),
        (winner.clone(), 1)
    );

    // 都读到版本 1 后各自修改：先保存的成功，后保存的带着旧版本得到 409，存储仍是先保存的值。
    assert_eq!(first.save_settings(&with_days(60), 1).await.unwrap(), 2);
    let stale = second.save_settings(&with_days(90), 1).await.unwrap_err();
    assert_eq!(code(&stale), (409, Some("settings_version_conflict")));
    assert_eq!(
        second.settings::<Billing>().await.unwrap(),
        (with_days(60), 2)
    );
    assert_eq!(second.save_settings(&with_days(90), 2).await.unwrap(), 3);
    one.shutdown().await.unwrap();
    two.shutdown().await.unwrap();
}

/// 与 `Billing` 同名的旧形状：只有一个字段。模拟换版本前后的代码，手写实现不进派生宏的组名清单，
/// 同一个测试 binary 里与 `Billing` 并存也不触发同名检查。
#[derive(Serialize, Deserialize, Default)]
struct EarlierBilling {
    trial_days: u32,
}

impl SettingsGroup for EarlierBilling {
    const NAME: &'static str = "billing";
    const LABEL: &'static str = "Billing";
    const FIELDS: &'static [SettingsField] = &[];
}

/// 与 `Billing` 同名、字段类型不同的形状。
#[derive(Serialize, Deserialize, Default)]
struct RetypedBilling {
    trial_days: String,
}

impl SettingsGroup for RetypedBilling {
    const NAME: &'static str = "billing";
    const LABEL: &'static str = "Billing";
    const FIELDS: &'static [SettingsField] = &[];
}

#[tokio::test]
async fn stored_values_missing_fields_take_defaults_and_an_unreadable_field_loses_nothing_else() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let app = running.app().clone();
    app.save_settings(&EarlierBilling { trial_days: 7 }, 0)
        .await
        .unwrap();
    assert_eq!(app.settings::<Billing>().await.unwrap(), (with_days(7), 1));

    let customised = Billing {
        trial_days: 30,
        invoice_prefix: "ORD".to_owned(),
        plans: vec!["pro".to_owned()],
        ..Billing::default()
    };
    app.save_settings(&customised, 1).await.unwrap();
    // 旧形状只写自己的字段，别的键留在存储里；读回时只有类型不符的 `trial_days` 回到缺省值。
    app.save_settings(
        &RetypedBilling {
            trial_days: "seven".to_owned(),
        },
        2,
    )
    .await
    .unwrap();
    let readable = Billing {
        trial_days: Billing::default().trial_days,
        ..customised.clone()
    };
    let (read, version) = app.settings::<Billing>().await.unwrap();
    assert_eq!((read.clone(), version), (readable, 3));

    // 在读到的值上改一处再保存，`#[settings(skip)]` 的 `plans` 与其余字段都保留存储值。
    let edited = Billing {
        trial_days: 8,
        ..read
    };
    assert_eq!(app.save_settings(&edited, 3).await.unwrap(), 4);
    let expected = Billing {
        trial_days: 8,
        ..customised
    };
    assert_eq!(app.settings::<Billing>().await.unwrap(), (expected, 4));
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn a_group_over_the_size_limit_is_refused_and_not_stored() {
    let db = sqlite();
    let mut running = serving(&db.url).boot().await.unwrap();
    let app = running.app().clone();
    let huge = Billing {
        invoice_prefix: "x".repeat(MAX_SETTINGS_BYTES),
        ..Billing::default()
    };
    let error = app.save_settings(&huge, 0).await.unwrap_err();
    assert_eq!(code(&error), (422, Some("settings_too_large")));
    assert_eq!(
        app.settings::<Billing>().await.unwrap(),
        (Billing::default(), 0)
    );
    running.shutdown().await.unwrap();
}

#[tokio::test]
async fn without_the_plugin_reads_are_a_500() {
    let mut running = PluginHarness::new().boot().await.unwrap();
    let error = running.app().settings::<Billing>().await.unwrap_err();
    assert_eq!(code(&error), (500, Some("state_not_registered")));
    running.shutdown().await.unwrap();
}
