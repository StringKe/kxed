use crate::seaorm::SqlDialect;
use kxed_core::audit::{
    actor_id_type, actor_id_zero, now_expr, timestamp_type, ActorIdKind, AUDIT_COLUMNS,
    MAX_ACTOR_TYPE_BYTES,
};

pub(super) fn push_table(
    stmts: &mut Vec<String>,
    mysql: bool,
    base_opts: &str,
    table: &str,
    comment: &str,
    columns: &str,
    indexes: &[(bool, String, &str, &str)],
) {
    let mut inline = String::new();
    if mysql {
        for (unique, name, cols, index_comment) in indexes {
            let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
            inline.push_str(&format!(
                ", {kind} {name} ({cols}) COMMENT '{}'",
                index_comment.replace('\'', "''")
            ));
        }
    }
    let suffix = if mysql {
        format!("{base_opts} COMMENT = '{}'", comment.replace('\'', "''"))
    } else {
        base_opts.to_owned()
    };
    stmts.push(format!(
        "CREATE TABLE IF NOT EXISTS {table} ({columns}{inline}){suffix}"
    ));
    if !mysql {
        for (unique, name, cols, _) in indexes {
            let kind = if *unique { "UNIQUE INDEX" } else { "INDEX" };
            stmts.push(format!(
                "CREATE {kind} IF NOT EXISTS {name} ON {table} ({cols})"
            ));
        }
    }
}

pub(super) fn cc(mysql: bool, text: &str) -> String {
    if mysql {
        format!(" COMMENT '{}'", text.replace('\'', "''"))
    } else {
        String::new()
    }
}

pub(super) fn audit_cols_sql(dialect: SqlDialect, kind: ActorIdKind) -> String {
    let ts = timestamp_type(dialect);
    let now = match dialect {
        SqlDialect::Postgres => "CURRENT_TIMESTAMP".to_owned(),
        SqlDialect::TiDb => now_expr(dialect).to_owned(),
        SqlDialect::MySql | SqlDialect::Sqlite => format!("({})", now_expr(dialect)),
    };
    let id = actor_id_type(dialect, kind);
    let zero = actor_id_zero(dialect, kind);
    let actor_t = format!("VARCHAR({MAX_ACTOR_TYPE_BYTES})");
    let mysql = dialect.is_mysql_family();
    let [c_at, c_id, c_ty, u_at, u_id, u_ty, d_at, d_id, d_ty] = AUDIT_COLUMNS;
    format!(
        "{c_at} {ts} NOT NULL DEFAULT {now}{}, {c_id} {id} NOT NULL DEFAULT {zero}{}, \
         {c_ty} {actor_t} NOT NULL DEFAULT ''{}, {u_at} {ts} NOT NULL DEFAULT {now}{}, \
         {u_id} {id} NOT NULL DEFAULT {zero}{}, {u_ty} {actor_t} NOT NULL DEFAULT ''{}, \
         {d_at} {ts} NULL{}, {d_id} {id} NULL{}, {d_ty} {actor_t} NULL{}",
        cc(mysql, "创建时间"),
        cc(mysql, "创建人 ID"),
        cc(mysql, "创建人类型"),
        cc(mysql, "更新时间"),
        cc(mysql, "更新人 ID"),
        cc(mysql, "更新人类型"),
        cc(mysql, "软删除时间"),
        cc(mysql, "删除人 ID"),
        cc(mysql, "删除人类型"),
    )
}
