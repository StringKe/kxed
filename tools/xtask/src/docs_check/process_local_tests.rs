use super::process_local::{check, surfaces};

const TOPOLOGY: &str = "impl ProcessLocalSurface {\n    pub const fn name(self) -> &'static str {\n        match self {\n            Self::Session => \"session\",\n            Self::ObjectStore => \"object_store\",\n        }\n    }\n\n    pub fn parse(name: &str) -> Option<Self> {\n        Self::ALL.into_iter().find(|surface| surface.name() == \"ignored\")\n    }\n}\n";

fn scaling(rows: &[&str]) -> String {
    let rows: String = rows
        .iter()
        .map(|name| format!("| `{name}` | 进程内 | 分裂 | 共享 |\n"))
        .collect();
    format!(
        "# 扩容指南\n\n## 进程内数据的判定\n\n| 名字 | 进程内实现 | 按进程分裂的后果 | 共享做法 |\n|---|---|---|---|\n{rows}\n| 时机 | 行为 |\n|---|---|\n| `fabric.seeds` | 启动失败 |\n"
    )
}

#[test]
fn surface_names_come_from_the_name_function_only() {
    let names: Vec<String> = surfaces(TOPOLOGY).unwrap().into_iter().collect();
    assert_eq!(names, ["object_store", "session"]);
    assert!(
        surfaces("pub enum Empty {}\n")
            .unwrap_err()
            .contains("has no `pub const fn name(self)`")
    );
}

#[test]
fn the_scaling_table_lists_every_surface_and_nothing_else() {
    assert_eq!(
        check(&scaling(&["session", "object_store"]), TOPOLOGY),
        Vec::<String>::new()
    );
    assert_eq!(
        check(&scaling(&["session", "search"]), TOPOLOGY),
        [
            "docs/how-to/SCALING.md:7: `object_store` is a ProcessLocalSurface name in crates/core/src/topology.rs but has no row in the 进程内数据的判定 table",
            "docs/how-to/SCALING.md:7: `search` is in the 进程内数据的判定 table but is not a ProcessLocalSurface name in crates/core/src/topology.rs",
        ]
    );
    assert!(
        check("# 扩容指南\n", TOPOLOGY)[0]
            .contains("has no table under a `进程内数据的判定` heading")
    );
}
