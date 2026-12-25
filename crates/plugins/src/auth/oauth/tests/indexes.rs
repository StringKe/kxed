use crate::auth::oauth::{OAuthIdentityStore, OAuthTables, SqlOAuthIdentityStore};
use sea_orm::{ConnectionTrait, Database, DatabaseConnection, DbBackend};
use std::time::{SystemTime, UNIX_EPOCH};

#[tokio::test]
async fn oauth_indexes_survive_partial_upgrades() {
    verify(Database::connect("sqlite::memory:").await.unwrap()).await;
}

#[tokio::test]
#[ignore = "requires KXED_TEST_AUTH_DATABASE_URL for PostgreSQL, MySQL or TiDB"]
async fn shared_database_oauth_indexes_survive_partial_upgrades() {
    let url = std::env::var("KXED_TEST_AUTH_DATABASE_URL").unwrap();
    verify(Database::connect(url).await.unwrap()).await;
}

async fn verify(db: DatabaseConnection) {
    let id = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    if db.get_database_backend() == DbBackend::Postgres {
        quoted_scope_must_not_satisfy_the_unique_key(&db, id).await;
    }
    for mask in (0..8).rev() {
        let tables = OAuthTables::new(format!("oauth_{id}_{mask}")).unwrap();
        let table = &tables.identities;
        let external = tables.external_index();
        let subject = tables.subject_index();
        db.execute_unprepared(&format!(
            "CREATE TABLE {table} (
                id BIGINT PRIMARY KEY, provider VARCHAR(64) NOT NULL, external_sub VARCHAR(255) NOT NULL,
                subject VARCHAR(128) NOT NULL, email VARCHAR(320), email_verified SMALLINT NOT NULL DEFAULT 0,
                profile TEXT NOT NULL, linked_at BIGINT NOT NULL)"
        )).await.unwrap();
        if mask & 4 != 0 {
            db.execute_unprepared(&format!(
                "ALTER TABLE {table} ADD COLUMN scope VARCHAR(128) NOT NULL DEFAULT ''"
            ))
            .await
            .unwrap();
        }
        if mask & 1 != 0 {
            db.execute_unprepared(&format!(
                "CREATE UNIQUE INDEX {external} ON {table} (provider, external_sub)"
            ))
            .await
            .unwrap();
        }
        if mask & 2 != 0 {
            db.execute_unprepared(&format!("CREATE INDEX {subject} ON {table} (subject)"))
                .await
                .unwrap();
        }
        db.execute_unprepared(&format!(
            "INSERT INTO {table} (id, provider, external_sub, subject, profile, linked_at)
             VALUES (1, 'example', 'actor', 'legacy', '{{}}', 17)"
        ))
        .await
        .unwrap();

        SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
            .await
            .unwrap();
        let insert = |id| {
            format!(
            "INSERT INTO {table} (id, scope, provider, external_sub, subject, profile, linked_at)
             VALUES ({id}, 'other', 'example', 'actor', 'new', '{{}}', 18)"
        )
        };
        db.execute_unprepared(&insert(2)).await.unwrap();
        assert!(db.execute_unprepared(&insert(3)).await.is_err());
        let drop_index = |name: &str| {
            if db.get_database_backend() == DbBackend::MySql {
                format!("DROP INDEX {name} ON {table}")
            } else {
                format!("DROP INDEX {name}")
            }
        };
        for name in [&external, &subject] {
            db.execute_unprepared(&drop_index(name)).await.unwrap();
            SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
                .await
                .unwrap();
            assert!(db.execute_unprepared(&insert(3)).await.is_err());
            assert!(
                crate::seaorm::schema_current(&db, &[] as &[&str], &[&external, &subject])
                    .await
                    .unwrap()
            );
        }

        let store = SqlOAuthIdentityStore::new_with_tables(db.clone(), tables.clone())
            .await
            .unwrap();
        for (scope, expected) in [("", "legacy"), ("other", "new")] {
            let link = store
                .find_by_external_in_scope(scope, "example", "actor")
                .await
                .unwrap()
                .unwrap();
            assert_eq!(link.subject, expected);
        }
        if mask == 6 {
            db.execute_unprepared(&drop_index(&external)).await.unwrap();
            let keys = if db.get_database_backend() == DbBackend::MySql {
                "(scope, provider, external_sub(8))"
            } else {
                "(scope, provider, external_sub) WHERE scope = ''"
            };
            db.execute_unprepared(&format!("CREATE UNIQUE INDEX {external} ON {table} {keys}"))
                .await
                .unwrap();
            assert!(
                SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
                    .await
                    .is_err()
            );
            assert!(
                crate::seaorm::index_exists(&db, table, &external)
                    .await
                    .unwrap()
            );
            db.execute_unprepared(&drop_index(&external)).await.unwrap();
            SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
                .await
                .unwrap();
            assert!(db.execute_unprepared(&insert(3)).await.is_err());
        }
        if mask == 7 {
            db.execute_unprepared(&drop_index(&subject)).await.unwrap();
            db.execute_unprepared(&format!("CREATE INDEX {subject} ON {table} (email)"))
                .await
                .unwrap();
            for _ in 0..2 {
                assert!(
                    SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
                        .await
                        .is_err()
                );
                assert!(
                    crate::seaorm::schema_current(&db, &[] as &[&str], &[&subject])
                        .await
                        .unwrap()
                );
            }
        }
        db.execute_unprepared(&format!("DROP TABLE {table}"))
            .await
            .unwrap();
    }
    db.close().await.unwrap();
}

async fn legacy_sqlite() -> DatabaseConnection {
    let db = Database::connect("sqlite::memory:").await.unwrap();
    db.execute_unprepared(
        "CREATE TABLE actors (
            id INTEGER PRIMARY KEY, provider TEXT, external_sub TEXT, subject TEXT, email TEXT,
            email_verified SMALLINT NOT NULL DEFAULT 0, profile TEXT, linked_at BIGINT);
         CREATE UNIQUE INDEX actors_external ON actors (provider, external_sub);
         INSERT INTO actors VALUES (1, 'site', 'remote', 'original', NULL, 0, '{}', 17);",
    )
    .await
    .unwrap();
    db
}

const DUPLICATE: &str = "INSERT INTO main.actors (id, provider, external_sub, subject) \
                         VALUES (2, 'site', 'remote', 'duplicate')";

#[tokio::test]
async fn sqlite_oauth_upgrades_the_permanent_table_with_a_temporary_namesake() {
    let db = legacy_sqlite().await;
    let tables = OAuthTables::new("actors").unwrap();
    db.execute_unprepared(
        "CREATE INDEX actors_subject ON actors (subject);
         CREATE TEMP TABLE actors AS SELECT *, '' AS scope FROM main.actors;
         UPDATE temp.actors SET subject = 'temporary';",
    )
    .await
    .unwrap();
    let result = SqlOAuthIdentityStore::migrate_with_tables(&db, &tables).await;
    assert!(
        db.execute_unprepared(DUPLICATE).await.is_err(),
        "{result:?}"
    );
    result.unwrap();
    db.execute_unprepared("INSERT INTO temp.actors SELECT * FROM temp.actors")
        .await
        .unwrap();
    db.execute_unprepared("DROP TABLE temp.actors")
        .await
        .unwrap();
    let store = SqlOAuthIdentityStore::new_with_tables(db.clone(), tables)
        .await
        .unwrap();
    let mut link = store
        .find_by_external("site", "remote")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(link.subject, "original");
    link.subject = "second".into();
    store.link_in_scope("other", link).await.unwrap();
    assert_eq!(
        store
            .list_by_subject_in_scope("other", "second")
            .await
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        store
            .find_by_external_in_scope("other", "site", "remote")
            .await
            .unwrap()
            .unwrap()
            .subject,
        "second"
    );
}

#[tokio::test]
async fn sqlite_oauth_failed_upgrade_restores_the_legacy_key() {
    let db = legacy_sqlite().await;
    let tables = OAuthTables::new("actors").unwrap();
    db.execute_unprepared(
        "CREATE TABLE unrelated (name TEXT);
         CREATE UNIQUE INDEX actors_subject ON unrelated (name);
         INSERT INTO unrelated VALUES ('kept');",
    )
    .await
    .unwrap();
    let migrate = || SqlOAuthIdentityStore::migrate_with_tables(&db, &tables);
    assert!(migrate().await.is_err());
    assert!(db.execute_unprepared(DUPLICATE).await.is_err());
    assert!(
        db.execute_unprepared("INSERT INTO unrelated VALUES ('kept')")
            .await
            .is_err()
    );
    assert!(
        db.execute_unprepared("SELECT scope FROM main.actors")
            .await
            .is_err()
    );
    db.execute_unprepared("DROP TABLE unrelated").await.unwrap();
    migrate().await.unwrap();
    db.execute_unprepared("SELECT scope FROM main.actors")
        .await
        .unwrap();
    assert!(db.execute_unprepared(DUPLICATE).await.is_err());
}

#[cfg(feature = "seaorm-migration")]
#[tokio::test]
async fn sqlite_oauth_migrations_respect_the_outer_transaction_and_restore_its_table() {
    use crate::auth::oauth::oauth_migrations_with_tables;
    use sea_orm::TransactionTrait;
    use sea_orm_migration::SchemaManager;
    let db = legacy_sqlite().await;
    let migrations = oauth_migrations_with_tables(OAuthTables::new("actors").unwrap());
    db.execute_unprepared("CREATE TEMP TABLE actors (marker TEXT)")
        .await
        .unwrap();
    for migration in &migrations[..2] {
        let tx = db.begin().await.unwrap();
        migration.up(&SchemaManager::new(&tx)).await.unwrap();
        tx.execute_unprepared("SELECT scope FROM main.actors")
            .await
            .unwrap();
        assert!(
            tx.execute_unprepared("SELECT scope FROM temp.actors")
                .await
                .is_err()
        );
        tx.rollback().await.unwrap();
        assert!(
            db.execute_unprepared("SELECT scope FROM main.actors")
                .await
                .is_err()
        );
        assert!(db.execute_unprepared(DUPLICATE).await.is_err());
    }
    for migration in &migrations[2..] {
        let tx = db.begin().await.unwrap();
        migration.up(&SchemaManager::new(&tx)).await.unwrap();
        tx.rollback().await.unwrap();
        db.execute_unprepared("SELECT marker FROM temp.actors")
            .await
            .unwrap();
    }
    migrations[0].down(&SchemaManager::new(&db)).await.unwrap();
    db.execute_unprepared("SELECT marker FROM temp.actors")
        .await
        .unwrap();
    assert!(
        db.execute_unprepared("SELECT id FROM main.actors")
            .await
            .is_err()
    );
}

async fn quoted_scope_must_not_satisfy_the_unique_key(db: &DatabaseConnection, id: u128) {
    let tables = OAuthTables::new(format!("oauth_quoted_{id}")).unwrap();
    let table = &tables.identities;
    let external = tables.external_index();
    SqlOAuthIdentityStore::migrate_with_tables(db, &tables)
        .await
        .unwrap();
    db.execute_unprepared(&format!(
        r#"ALTER TABLE {table} ADD COLUMN "SCOPE" TEXT NOT NULL DEFAULT '';
           DROP INDEX {external};
           CREATE UNIQUE INDEX {external} ON {table} ("SCOPE", provider, external_sub);"#
    ))
    .await
    .unwrap();
    let outcome = SqlOAuthIdentityStore::migrate_with_tables(db, &tables).await;
    let insert = |id, scope| {
        format!(
            "INSERT INTO {table} (id, scope, provider, external_sub, subject, profile, linked_at)
         VALUES ({id}, '{scope}', 'site', 'remote', 'user', '{{}}', 17)"
        )
    };
    db.execute_unprepared(&insert(1, "a")).await.unwrap();
    let conflict = db.execute_unprepared(&insert(2, "b")).await;
    db.execute_unprepared(&format!("DROP TABLE {table}"))
        .await
        .unwrap();
    assert!(outcome.is_err(), "quoted SCOPE is not scope");
    assert!(conflict.is_err(), "the existing unique key was removed");
}
