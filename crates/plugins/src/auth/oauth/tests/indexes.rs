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
            assert!(SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
                .await
                .is_err());
            assert!(crate::seaorm::index_exists(&db, table, &external)
                .await
                .unwrap());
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
                assert!(SqlOAuthIdentityStore::migrate_with_tables(&db, &tables)
                    .await
                    .is_err());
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
