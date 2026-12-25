//! SQL 账本写事务方言适配语句：兼容 SQLite / PostgreSQL（`ON CONFLICT`）与 MySQL / TiDB（`INSERT IGNORE` / `ON DUPLICATE KEY UPDATE`）。

use kxed_plugins::seaorm::sea_orm::DbBackend;

pub(super) fn insert_group_sql(backend: DbBackend, groups: &str) -> String {
    if backend == DbBackend::MySql {
        format!(
            "INSERT IGNORE INTO {groups} (group_id, fence, commit_seq, snapshot_seq, snapshot_blob, updated_at_ms) VALUES (?, ?, 0, 0, NULL, 0)"
        )
    } else {
        format!(
            "INSERT INTO {groups} (group_id, fence, commit_seq, snapshot_seq, snapshot_blob, updated_at_ms) VALUES (?, ?, 0, 0, NULL, 0) ON CONFLICT (group_id) DO NOTHING"
        )
    }
}

pub(super) fn insert_event_sql(backend: DbBackend, events: &str) -> String {
    if backend == DbBackend::MySql {
        format!(
            "INSERT IGNORE INTO {events} (group_id, commit_seq, fence, timestamp_ms, payload) VALUES (?, ?, ?, ?, ?)"
        )
    } else {
        format!(
            "INSERT INTO {events} (group_id, commit_seq, fence, timestamp_ms, payload) VALUES (?, ?, ?, ?, ?) ON CONFLICT (group_id, commit_seq) DO NOTHING"
        )
    }
}

pub(super) fn upsert_account_sql(backend: DbBackend, accounts: &str) -> String {
    if backend == DbBackend::MySql {
        format!(
            "INSERT INTO {accounts} (group_id, account_id, ledger, code, flags, payload) VALUES (?, ?, ?, ?, ?, ?) ON DUPLICATE KEY UPDATE ledger = VALUES(ledger), code = VALUES(code), flags = VALUES(flags), payload = VALUES(payload)"
        )
    } else {
        format!(
            "INSERT INTO {accounts} (group_id, account_id, ledger, code, flags, payload) VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (group_id, account_id) DO UPDATE SET ledger = excluded.ledger, code = excluded.code, flags = excluded.flags, payload = excluded.payload"
        )
    }
}

pub(super) fn insert_transfer_sql(backend: DbBackend, transfers: &str) -> String {
    if backend == DbBackend::MySql {
        format!(
            "INSERT IGNORE INTO {transfers} (group_id, transfer_id, commit_seq, effective_amount, status, pending_state, expires_at_ms, voided, refunded_amount, payload) VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?, ?)"
        )
    } else {
        format!(
            "INSERT INTO {transfers} (group_id, transfer_id, commit_seq, effective_amount, status, pending_state, expires_at_ms, voided, refunded_amount, payload) VALUES (?, ?, ?, ?, ?, ?, ?, 0, ?, ?) ON CONFLICT (group_id, transfer_id) DO NOTHING"
        )
    }
}

pub(super) fn insert_tombstone_sql(backend: DbBackend, tombstones: &str) -> String {
    if backend == DbBackend::MySql {
        format!(
            "INSERT IGNORE INTO {tombstones} (group_id, target_transfer_id, void_transfer_id, timestamp_ms) VALUES (?, ?, ?, ?)"
        )
    } else {
        format!(
            "INSERT INTO {tombstones} (group_id, target_transfer_id, void_transfer_id, timestamp_ms) VALUES (?, ?, ?, ?) ON CONFLICT (group_id, target_transfer_id) DO NOTHING"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{
        insert_event_sql, insert_group_sql, insert_tombstone_sql, insert_transfer_sql,
        upsert_account_sql,
    };
    use kxed_plugins::seaorm::sea_orm::DbBackend;

    #[test]
    fn mysql_uses_insert_ignore_and_on_duplicate_key_update() {
        assert!(insert_group_sql(DbBackend::MySql, "g").starts_with("INSERT IGNORE INTO g "));
        assert!(insert_event_sql(DbBackend::MySql, "e").starts_with("INSERT IGNORE INTO e "));
        assert!(insert_transfer_sql(DbBackend::MySql, "tr").starts_with("INSERT IGNORE INTO tr "));
        assert!(insert_tombstone_sql(DbBackend::MySql, "tb").starts_with("INSERT IGNORE INTO tb "));
        assert!(upsert_account_sql(DbBackend::MySql, "a").contains("ON DUPLICATE KEY UPDATE"));

        for backend in [DbBackend::Sqlite, DbBackend::Postgres] {
            assert!(insert_group_sql(backend, "g").contains("ON CONFLICT (group_id) DO NOTHING"));
            assert!(
                upsert_account_sql(backend, "a").contains("ON CONFLICT (group_id, account_id)")
            );
        }
    }
}
