//! 核对定义数据库迁移（`pub fn migrations(` 或 `MigrationTrait`）的官方插件已接入统一迁移注册表 `PluginMigrations`，防止新库启动漏表 panic。

use std::collections::BTreeMap;
use std::path::Path;

/// 对给定插件源码映射（插件名 -> 合并后的生产源码）核对迁移注册完整性。
pub(crate) fn violations(plugin_sources: &BTreeMap<String, String>) -> Vec<String> {
    let mut found = Vec::new();
    for (plugin, source) in plugin_sources {
        if plugin == "seaorm" {
            continue;
        }
        let defines_migrations = source.contains("pub fn migrations(")
            || source.contains("impl MigrationTrait for")
            || source.contains("Vec<Box<dyn MigrationTrait>>");
        if !defines_migrations {
            continue;
        }
        let registered = source.contains("PluginMigrations")
            || source.contains("register_migrations")
            || source.contains("// migrations-manual:");
        if !registered {
            found.push(format!(
                "crates/plugins/src/{plugin}: defines SQL migrations without registering `PluginMigrations` in PluginDeclaration (or documenting `// migrations-manual: <reason>`)"
            ));
        }
    }
    found
}

/// 扫描 `crates/plugins/src/<plugin>`（以及若存在的同名底包 `crates/<plugin>/src`，如 `crates/livecell/src`）下所有非测试 `.rs` 文件并核对迁移注册完整性。
pub(crate) fn workspace_violations(root: &Path) -> Vec<String> {
    let plugins_dir = root.join("crates/plugins/src");
    let Ok(entries) = std::fs::read_dir(&plugins_dir) else {
        return Vec::new();
    };
    let mut sources = BTreeMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let mut combined = String::new();
        collect_prod_rs(&path, &mut combined);
        let companion_crate_src = root.join("crates").join(name).join("src");
        if companion_crate_src.is_dir() {
            collect_prod_rs(&companion_crate_src, &mut combined);
        }
        sources.insert(name.to_owned(), combined);
    }
    violations(&sources)
}

fn collect_prod_rs(dir: &Path, out: &mut String) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if name != "tests" {
                collect_prod_rs(&path, out);
            }
            continue;
        }
        if name.ends_with(".rs")
            && name != "tests.rs"
            && !name.ends_with("_tests.rs")
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            out.push_str(&text);
            out.push('\n');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::violations;
    use std::collections::BTreeMap;

    #[test]
    fn flags_unregistered_plugin_migrations_and_accepts_declared_ones() {
        let mut sources = BTreeMap::new();
        sources.insert(
            "audit".to_owned(),
            "pub fn migrations() -> Vec<Box<dyn MigrationTrait>> { vec![] }".to_owned(),
        );
        sources.insert(
            "features".to_owned(),
            "pub fn migrations() -> Vec<Box<dyn MigrationTrait>> { vec![] }\nfn declare() { decl.publish(PluginMigrations::new(Self::migrations)); }".to_owned(),
        );
        sources.insert(
            "stateless".to_owned(),
            "pub struct StatelessPlugin;".to_owned(),
        );

        let found = violations(&sources);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(found[0].contains("crates/plugins/src/audit"), "{found:?}");
    }

    #[test]
    fn scans_companion_crate_migrations_for_plugin_wrapper() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = temp.path();
        std::fs::create_dir_all(root.join("crates/plugins/src/livecell/fly")).unwrap();
        std::fs::create_dir_all(root.join("crates/livecell/src/fly/seaorm")).unwrap();
        std::fs::write(
            root.join("crates/livecell/src/fly/seaorm/migration.rs"),
            "impl MigrationTrait for AccountTables {}",
        )
        .unwrap();
        std::fs::write(
            root.join("crates/plugins/src/livecell/fly/database.rs"),
            "impl Plugin for FlyDatabaseAccountPlugin { fn declare(&self, _: &mut PluginDeclaration) {} }",
        )
        .unwrap();

        let found = super::workspace_violations(root);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].contains("crates/plugins/src/livecell"),
            "{found:?}"
        );

        std::fs::write(
            root.join("crates/plugins/src/livecell/fly/database.rs"),
            "impl Plugin for FlyDatabaseAccountPlugin { fn declare(&self, d: &mut PluginDeclaration) { d.publish(PluginMigrations::new(\"fly_accounts\", 20, m)); } }",
        )
        .unwrap();
        assert!(super::workspace_violations(root).is_empty());
    }
}
