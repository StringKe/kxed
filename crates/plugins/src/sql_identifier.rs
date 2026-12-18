pub use kxed_core::database::MAX_TABLE_NAME_LEN as MAX_SQL_IDENTIFIER_LEN;

/// 仅接受 1 至 63 个 ASCII 字节，首位为字母或下划线，后续也可用数字。
pub fn is_valid_sql_identifier(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > MAX_SQL_IDENTIFIER_LEN {
        return false;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return false;
    }
    bytes[1..]
        .iter()
        .all(|byte| byte.is_ascii_alphanumeric() || *byte == b'_')
}

#[cfg(any(feature = "cache-sql", feature = "notify",))]
pub(super) fn index_names<const N: usize>(
    dialect: crate::seaorm::SqlDialect,
    tables: &[&str],
    keys: [(&str, &str); N],
) -> [String; N] {
    use crate::seaorm::SqlDialect;
    let mut names = keys.map(|(table, suffix)| format!("{table}_{suffix}"));
    let limit = match dialect {
        SqlDialect::Sqlite => return names,
        SqlDialect::Postgres => MAX_SQL_IDENTIFIER_LEN,
        SqlDialect::MySql | SqlDialect::TiDb => 64,
    };
    if names.iter().all(|name| name.len() <= limit) {
        return names;
    }
    let mut reserved: std::collections::BTreeSet<_> = tables
        .iter()
        .copied()
        .chain(
            names
                .iter()
                .map(String::as_str)
                .filter(|name| name.len() <= limit),
        )
        .map(|name| name.to_ascii_lowercase())
        .collect();
    for (name, (table, suffix)) in names.iter_mut().zip(keys) {
        if name.len() <= limit {
            continue;
        }
        if dialect == SqlDialect::Postgres {
            // 旧库保留 PostgreSQL 截断后的物理名，和表名或另一个索引冲突时才改名。
            if reserved.insert(name[..limit].to_ascii_lowercase()) {
                name.truncate(limit);
            } else {
                *name = derived_index_name(&table.to_ascii_lowercase(), suffix);
            }
        } else {
            *name = derived_index_name(table, suffix);
        }
    }
    names
}

#[cfg(any(
    feature = "cache-sql",
    feature = "notify",
    feature = "webhook-sql",
    feature = "reliable-push-sql",
    all(feature = "auth-oauth", feature = "seaorm")
))]
pub(super) fn derived_index_name(table: &str, suffix: &str) -> String {
    let full = format!("{table}_{suffix}");
    if full.len() <= MAX_SQL_IDENTIFIER_LEN {
        return full;
    }
    let hash = fnv1a_64(full.as_bytes());
    let tag = format!("{hash:08x}");
    let tag = &tag[..8];
    let overhead = 1 + tag.len() + 1 + suffix.len();
    let keep = MAX_SQL_IDENTIFIER_LEN.saturating_sub(overhead);
    format!("{}_{}_{}", &table[..keep.min(table.len())], tag, suffix)
}

#[cfg(any(feature = "i18n-db", feature = "search"))]
pub(super) fn fnv1a_hex8(bytes: &[u8]) -> String {
    let hash = fnv1a_64(bytes);
    format!("{:08x}", (hash >> 32) ^ (hash & 0xffff_ffff))
}

#[cfg(any(
    feature = "cache-sql",
    feature = "notify",
    feature = "webhook-sql",
    feature = "reliable-push-sql",
    all(feature = "auth-oauth", feature = "seaorm"),
    feature = "i18n-db",
    feature = "search"
))]
fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_names_match_core_for_each_ascii_position_and_length_boundary() {
        for n in [0, 1, 2, 62, 63, 64, 65] {
            let base = "A".repeat(n);
            for index in 0..=n {
                for ch in (0..=127).map(char::from).chain(['é', '用', '🙂']) {
                    let mut name = base.clone();
                    name.insert(index, ch);
                    assert_eq!(
                        is_valid_sql_identifier(&name),
                        kxed_core::database::validate_table_name(&name).is_ok(),
                        "{name:?}"
                    );
                }
            }
        }
        assert!(!is_valid_sql_identifier(""));
    }

    #[cfg(any(
        feature = "cache-sql",
        feature = "notify",
        feature = "webhook-sql",
        feature = "reliable-push-sql",
        all(feature = "auth-oauth", feature = "seaorm")
    ))]
    #[test]
    fn derived_names_preserve_existing_prefixes_and_suffixes() {
        for len in 1..=MAX_SQL_IDENTIFIER_LEN {
            let table = "t".repeat(len);
            for suffix in ["external", "subject", "expiry", "rank", "due", "owner"] {
                let name = derived_index_name(&table, suffix);
                let full = format!("{table}_{suffix}");
                assert!(is_valid_sql_identifier(&name));
                if full.len() <= MAX_SQL_IDENTIFIER_LEN {
                    assert_eq!(name, full);
                } else {
                    assert_eq!(name.len(), MAX_SQL_IDENTIFIER_LEN);
                    assert!(name.ends_with(&format!("_{suffix}")));
                }
            }
        }
    }
}
