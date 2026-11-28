//! `Encrypted<T>` 的加解密与落库往返，以及 `db rekey` 在换 key 前后的可读性与重复运行。
#![cfg(feature = "seaorm-sqlite")]

use crate::seaorm::{AppCtxDatabase, Encrypted, SeaOrmPlugin};
use kxed_core::command::{command_registrations, CommandProcess, Output, ParsedArgs};
use kxed_core::crypto::{AppCtxCrypto, AppKey, Crypto};
use kxed_core::plugin::PluginManager;
use kxed_core::{AppCtx, AppErr, CallFailure, ConfigLoader, StatusCode};
use sea_orm::{ActiveModelTrait, ActiveValue::Set, ConnectionTrait, EntityTrait};
use serde::{Deserialize, Serialize};

const OLD_KEY: &str =
    "YWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYWFhYQ==";
const NEW_KEY: &str =
    "YmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYmJiYg==";
const PURPOSE: &str = "kxed_encrypted_people.phone";

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Phone {
    number: String,
}

mod person {
    use super::Phone;
    use crate::seaorm::Encrypted;
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, DeriveEntityModel)]
    #[sea_orm(table_name = "kxed_encrypted_people")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        #[sea_orm(column_type = "Text")]
        pub phone: Encrypted<Phone>,
        #[sea_orm(column_type = "Text", nullable)]
        pub backup: Option<Encrypted<Phone>>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

fn crypto(current: &str, previous: Option<&str>) -> Crypto {
    let crypto = Crypto::new(AppKey::from_base64(current).unwrap());
    match previous {
        Some(key) => crypto.with_previous(AppKey::from_base64(key).unwrap()),
        None => crypto,
    }
}

fn phone(number: &str) -> Phone {
    Phone {
        number: number.to_owned(),
    }
}

#[test]
fn encrypted_values_open_only_with_their_purpose_and_a_configured_key() {
    let old = crypto(OLD_KEY, None);
    let sealed = Encrypted::seal(&old, PURPOSE, &phone("1")).unwrap();
    assert_eq!(sealed.open(&old, PURPOSE).unwrap(), phone("1"));
    assert_eq!(format!("{sealed:?}"), "Encrypted(..)");

    let rotated = crypto(NEW_KEY, Some(OLD_KEY));
    assert_eq!(sealed.open(&rotated, PURPOSE).unwrap(), phone("1"));
    for failure in [
        sealed.open(&crypto(NEW_KEY, None), PURPOSE),
        sealed.open(&old, "kxed_encrypted_people.backup"),
    ] {
        let error = AppErr::from(failure.unwrap_err());
        assert_eq!(
            (error.status(), error.code()),
            (StatusCode::BAD_REQUEST, Some("decrypt_failed"))
        );
    }
    let stored = sea_orm::Value::from("not-a-ciphertext".to_owned());
    let tampered = <Encrypted<Phone> as sea_orm::sea_query::ValueType>::try_from(stored).unwrap();
    assert_eq!(
        tampered.open(&old, PURPOSE).unwrap_err().code(),
        "decrypt_failed"
    );
}

async fn boot(url: &str, current: &str, previous: &[&str]) -> PluginManager {
    let repository = ConfigLoader::testing()
        .with_override("database.url", url)
        .unwrap()
        .with_override("app.key", current)
        .unwrap()
        .with_override("app.previous_keys", previous.to_vec())
        .unwrap()
        .load()
        .unwrap();
    let mut manager = PluginManager::new();
    manager.provide_framework_state(repository).unwrap();
    manager.provide_framework_state(CommandProcess).unwrap();
    manager.register(SeaOrmPlugin::new()).unwrap();
    manager.boot().await.unwrap();
    manager
}

async fn rekey(ctx: &AppCtx, column: &str) -> Vec<(String, String)> {
    let registration = command_registrations()
        .into_iter()
        .find(|registration| registration.path == ["db", "rekey"])
        .expect("db rekey is registered");
    assert!(registration.destructive);
    let mut parsed = ParsedArgs::new();
    parsed.push("entity", "kxed_encrypted_people");
    parsed.push("column", column);
    parsed.push("purpose", PURPOSE);
    // 命令行上的缺省值由 clap 填入，直接构造 ParsedArgs 时要自己给出。
    parsed.push("key", "id");
    let command = (registration.parse)(&parsed).expect("arguments parse");
    (registration.check)(&*command, ctx).await.unwrap();
    match (registration.run)(command, ctx.clone()).await.unwrap() {
        Output::Record(record) => record
            .fields()
            .iter()
            .map(|(name, value)| (name.to_string(), value.text().to_owned()))
            .collect(),
        other => panic!("expected a record, got {other:?}"),
    }
}

fn counts(rekeyed: u64, unreadable: u64) -> Vec<(String, String)> {
    vec![
        ("rekeyed".to_owned(), rekeyed.to_string()),
        ("unreadable".to_owned(), unreadable.to_string()),
    ]
}

#[tokio::test]
async fn rekey_moves_every_value_to_the_current_key_and_runs_again_as_a_no_op() {
    let directory = tempfile::tempdir().unwrap();
    let url = format!(
        "sqlite://{}?mode=rwc",
        directory.path().join("people.sqlite").display()
    );

    let mut before = boot(&url, OLD_KEY, &[]).await;
    let ctx = AppCtx::new(before.app_state());
    let db = ctx.db().unwrap();
    db.execute_unprepared(
        "CREATE TABLE kxed_encrypted_people (id INTEGER PRIMARY KEY, phone TEXT NOT NULL, backup TEXT)",
    )
    .await
    .unwrap();
    let old = ctx.crypto().unwrap();
    for id in 1..=3_i64 {
        person::ActiveModel {
            id: Set(id),
            phone: Set(Encrypted::seal(&old, PURPOSE, &phone(&id.to_string())).unwrap()),
            backup: Set(None),
        }
        .insert(&*db)
        .await
        .unwrap();
    }
    before.shutdown().await.unwrap();

    let mut rotated = boot(&url, NEW_KEY, &[OLD_KEY]).await;
    let ctx = AppCtx::new(rotated.app_state());
    let stored = person::Entity::find_by_id(2).one(&*ctx.db().unwrap()).await;
    let stored = stored.unwrap().unwrap();
    let both = ctx.crypto().unwrap();
    assert_eq!(stored.phone.open(&both, PURPOSE).unwrap(), phone("2"));
    assert_eq!(rekey(&ctx, "phone").await, counts(3, 0));
    assert_eq!(rekey(&ctx, "phone").await, counts(0, 0));
    assert_eq!(rekey(&ctx, "backup").await, counts(0, 0));
    rotated.shutdown().await.unwrap();

    let mut after = boot(&url, NEW_KEY, &[]).await;
    let ctx = AppCtx::new(after.app_state());
    let current = ctx.crypto().unwrap();
    let rows = person::Entity::find().all(&*ctx.db().unwrap()).await;
    for row in rows.unwrap() {
        assert_eq!(
            row.phone.open(&current, PURPOSE).unwrap(),
            phone(&row.id.to_string())
        );
    }
    after.shutdown().await.unwrap();
}
