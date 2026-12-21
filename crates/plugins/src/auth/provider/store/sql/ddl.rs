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
