#[cfg(feature = "cache-sql")]
use kxed_core::database::{MAX_TABLE_NAME_LEN, derived_index_name};
use kxed_core::database::{prefixed_table_name, validate_table_name};
use std::collections::BTreeSet;

pub const DEFAULT_ENTRIES_TABLE: &str = "kxed_cache_entries";
pub const DEFAULT_LOCKS_TABLE: &str = "kxed_cache_locks";
pub const DEFAULT_META_TABLE: &str = "kxed_cache_meta";
pub const DEFAULT_SORTED_SETS_TABLE: &str = "kxed_cache_sorted_sets";

const ENTRIES_SUFFIX: &str = "cache_entries";
const LOCKS_SUFFIX: &str = "cache_locks";
const META_SUFFIX: &str = "cache_meta";
const SORTED_SETS_SUFFIX: &str = "cache_sorted_sets";

/// `cache` SQL 后端使用的四张物理表名配置，默认为 `kxed_cache_entries`、`kxed_cache_locks`、`kxed_cache_meta`、`kxed_cache_sorted_sets`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheTables {
    pub entries: String,
    pub locks: String,
    pub meta: String,
    pub sorted_sets: String,
}

impl Default for CacheTables {
    fn default() -> Self {
        Self {
            entries: DEFAULT_ENTRIES_TABLE.to_owned(),
            locks: DEFAULT_LOCKS_TABLE.to_owned(),
            meta: DEFAULT_META_TABLE.to_owned(),
            sorted_sets: DEFAULT_SORTED_SETS_TABLE.to_owned(),
        }
    }
}

impl CacheTables {
    /// 显式指定四张表名并校验标识符格式与互不重复。
    pub fn new(
        entries: impl Into<String>,
        locks: impl Into<String>,
        meta: impl Into<String>,
        sorted_sets: impl Into<String>,
    ) -> Result<Self, String> {
        let tables = Self {
            entries: entries.into(),
            locks: locks.into(),
            meta: meta.into(),
            sorted_sets: sorted_sets.into(),
        };
        tables.validate()?;
        Ok(tables)
    }

    /// 按统一前缀派生四张表名（如 `"app"` 或 `"app_"` -> `app_cache_entries`、`app_cache_locks`、`app_cache_meta`、`app_cache_sorted_sets`）。
    pub fn with_prefix(prefix: &str) -> Result<Self, String> {
        let map = |field: &str, suffix: &str| {
            prefixed_table_name(prefix, suffix)
                .map_err(|error| format!("cache {field} table name: {error}"))
        };
        Self::new(
            map("entries", ENTRIES_SUFFIX)?,
            map("locks", LOCKS_SUFFIX)?,
            map("meta", META_SUFFIX)?,
            map("sorted_sets", SORTED_SETS_SUFFIX)?,
        )
    }

    /// 严格校验四张表名均满足 `^[a-zA-Z_][a-zA-Z0-9_]{0,62}$` 且互不重复。
    pub fn validate(&self) -> Result<(), String> {
        validate_ident("entries", &self.entries)?;
        validate_ident("locks", &self.locks)?;
        validate_ident("meta", &self.meta)?;
        validate_ident("sorted_sets", &self.sorted_sets)?;
        let unique: BTreeSet<&str> = [
            self.entries.as_str(),
            self.locks.as_str(),
            self.meta.as_str(),
            self.sorted_sets.as_str(),
        ]
        .into_iter()
        .collect();
        if unique.len() != 4 {
            return Err(
                "cache table names must be distinct across entries, locks, meta and sorted_sets"
                    .to_owned(),
            );
        }
        Ok(())
    }

    #[cfg(feature = "cache-sql")]
    pub(crate) fn index_names(&self, dialect: crate::seaorm::SqlDialect) -> [String; 4] {
        use crate::seaorm::SqlDialect;
        let tables = [
            self.entries.as_str(),
            self.locks.as_str(),
            self.meta.as_str(),
            self.sorted_sets.as_str(),
        ];
        let keys = [
            (self.entries.as_str(), "expiry"),
            (self.locks.as_str(), "expiry"),
            (self.sorted_sets.as_str(), "rank"),
            (self.sorted_sets.as_str(), "expiry"),
        ];
        let mut names = keys.map(|(table, suffix)| format!("{table}_{suffix}"));
        let limit = match dialect {
            SqlDialect::Sqlite => return names,
            SqlDialect::Postgres => MAX_TABLE_NAME_LEN,
            SqlDialect::MySql | SqlDialect::TiDb => 64,
        };
        if names.iter().all(|name| name.len() <= limit) {
            return names;
        }
        let mut reserved: BTreeSet<_> = tables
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
}

fn validate_ident(field: &str, name: &str) -> Result<(), String> {
    validate_table_name(name).map_err(|error| format!("cache {field} table name: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_matches_kxed_prefix() {
        assert_eq!(
            CacheTables::default(),
            CacheTables::with_prefix("kxed").unwrap()
        );
        assert_eq!(
            CacheTables::default(),
            CacheTables::with_prefix("kxed_").unwrap()
        );
        assert_eq!(
            CacheTables::with_prefix("app").unwrap(),
            CacheTables {
                entries: "app_cache_entries".to_owned(),
                locks: "app_cache_locks".to_owned(),
                meta: "app_cache_meta".to_owned(),
                sorted_sets: "app_cache_sorted_sets".to_owned(),
            }
        );
        assert_eq!(
            CacheTables::with_prefix("app").unwrap(),
            CacheTables::with_prefix("app_").unwrap()
        );
        assert!(CacheTables::with_prefix("").is_err());
    }

    #[test]
    fn rejects_invalid_identifiers_and_duplicates() {
        assert!(CacheTables::new("tenant.entries", "b", "c", "d").is_err());
        assert!(CacheTables::with_prefix("1bad_").is_err());
        assert!(CacheTables::with_prefix("bad-prefix_").is_err());
        assert!(CacheTables::with_prefix("bad;drop_").is_err());
        assert!(CacheTables::new("", "b", "c", "d").is_err());
        assert!(CacheTables::new("a".repeat(64), "b", "c", "d").is_err());
        assert!(CacheTables::new("a".repeat(63), "b", "c", "d").is_ok());
        assert!(CacheTables::new("dup", "dup", "c", "d").is_err());
        assert!(CacheTables::new("a", "b", "dup", "dup").is_err());
    }

    #[cfg(feature = "cache-sql")]
    #[test]
    fn long_index_names_follow_the_backend_identifier_limits() {
        use crate::seaorm::SqlDialect::{MySql, Postgres, Sqlite, TiDb};

        for len in 56..=63 {
            let base = "t".repeat(len - 1);
            let tables = CacheTables::new(
                format!("{base}a"),
                format!("{base}b"),
                format!("{base}c"),
                format!("{base}d"),
            )
            .unwrap();
            let full = tables.index_names(Sqlite);
            let pg = tables.index_names(Postgres);
            assert_eq!(pg.iter().collect::<BTreeSet<_>>().len(), 4);
            for (n, name) in pg.iter().enumerate() {
                assert!(name.len() <= 63);
                if len < 62 || (len == 62 && n != 3) {
                    assert_eq!(name, &full[n][..full[n].len().min(63)]);
                }
            }
            for dialect in [MySql, TiDb] {
                for (name, full) in tables.index_names(dialect).iter().zip(&full) {
                    assert!(name.len() <= 64);
                    if full.len() <= 64 {
                        assert_eq!(name, full);
                    }
                }
            }
        }
    }
}
