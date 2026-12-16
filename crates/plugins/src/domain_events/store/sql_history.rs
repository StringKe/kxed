use crate::domain_events::error::DomainEventError;
use crate::domain_events::history::{
    build_history_page, NormalizedHistoryQuery, OutboxHistoryPage,
};
use crate::domain_events::store::sql_query::{decode_outbox_row, OUTBOX_SELECT_COLS};
use crate::seaorm::sql::statement;
use sea_orm::{ConnectionTrait, DatabaseConnection, Value};

/// 只读游标分页查询历史 Outbox 事件（兼容 SQLite / PostgreSQL / MySQL / TiDB）。
pub(crate) async fn query_outbox_history_sql(
    db: &DatabaseConnection,
    outbox_table: &str,
    query: &NormalizedHistoryQuery,
) -> Result<OutboxHistoryPage, DomainEventError> {
    let mut sql = format!(
        "SELECT {OUTBOX_SELECT_COLS} FROM {outbox_table} WHERE event_name = ?"
    );
    let mut values: Vec<Value> = vec![Value::from(query.event_name.clone())];

    if query.statuses.len() == 1 {
        sql.push_str(" AND status = ?");
        values.push(Value::from(query.statuses[0].as_str()));
    } else if !query.statuses.is_empty() {
        let ph = vec!["?"; query.statuses.len()].join(", ");
        sql.push_str(&format!(" AND status IN ({ph})"));
        for status in &query.statuses {
            values.push(Value::from(status.as_str()));
        }
    }

    if let Some(from) = query.from_occurred_at_ms {
        sql.push_str(" AND occurred_at_ms >= ?");
        values.push(Value::from(from));
    }
    if let Some(to) = query.to_occurred_at_ms {
        sql.push_str(" AND occurred_at_ms < ?");
        values.push(Value::from(to));
    }

    if let Some(cursor) = query.cursor {
        sql.push_str(" AND (occurred_at_ms > ? OR (occurred_at_ms = ? AND id > ?))");
        values.push(Value::from(cursor.occurred_at_ms));
        values.push(Value::from(cursor.occurred_at_ms));
        values.push(Value::from(cursor.id));
    }

    if !query.entity_key_prefixes.is_empty() {
        let clauses: Vec<&str> = query
            .entity_key_prefixes
            .iter()
            .map(|_| "entity_key LIKE ? ESCAPE '!'")
            .collect();
        if clauses.len() == 1 {
            sql.push_str(" AND ");
            sql.push_str(clauses[0]);
        } else {
            sql.push_str(" AND (");
            sql.push_str(&clauses.join(" OR "));
            sql.push(')');
        }
        for prefix in &query.entity_key_prefixes {
            values.push(Value::from(format!("{}%", escape_like_prefix(prefix))));
        }
    }

    sql.push_str(" ORDER BY occurred_at_ms ASC, id ASC LIMIT ?");
    values.push(Value::from(i64::from(query.limit) + 1));

    let rows = db
        .query_all_raw(statement(db.get_database_backend(), &sql, values))
        .await
        .map_err(|err| DomainEventError::store("query_outbox_history", err))?;
    let records = rows
        .iter()
        .map(decode_outbox_row)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(build_history_page(records, query.limit))
}

fn escape_like_prefix(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 4);
    for ch in raw.chars() {
        if matches!(ch, '!' | '%' | '_') {
            out.push('!');
        }
        out.push(ch);
    }
    out
}
