use super::{AuthzTables, DatabaseBackend, SqlEntityStore};

fn column_bytes(ddl: &str, column: &str, bytes_per_char: usize) -> usize {
    let declaration = ddl
        .lines()
        .filter_map(|line| line.trim().split_once(' '))
        .find_map(|(name, ty)| (name == column).then_some(ty))
        .unwrap();
    match declaration.split_ascii_whitespace().next().unwrap() {
        "BIGINT" => 8,
        varchar => {
            let length = varchar
                .strip_prefix("VARCHAR(")
                .and_then(|width| width.strip_suffix(')'))
                .unwrap();
            length.parse::<usize>().unwrap() * bytes_per_char
        }
    }
}

#[test]
fn mysql_edge_keys_fit_the_3072_byte_limit_for_every_identifier_length() {
    for length in 1..=63 {
        let tables = AuthzTables::new("entities", "e".repeat(length), "policies").unwrap();
        let child = tables.edges_child_index();
        let ddl = SqlEntityStore::edges_table_ddl(DatabaseBackend::MySql, &tables.edges, &child);
        for key in [
            "PRIMARY KEY".to_owned(),
            format!("INDEX {child}"),
            format!("INDEX {}", tables.edges_parent_index()),
            format!("INDEX {}", tables.edges_revision_index()),
        ] {
            let (_, tail) = ddl.split_once(&format!("{key} (")).unwrap();
            let (columns, _) = tail.split_once(')').unwrap();
            for bytes_per_char in 1..=4 {
                let bytes: usize = columns
                    .split(',')
                    .map(|name| column_bytes(&ddl, name.trim(), bytes_per_char))
                    .sum();
                assert!(
                    bytes <= 3072,
                    "{key} ({columns}), {bytes_per_char} B/char: {bytes} B"
                );
            }
        }
    }
}
