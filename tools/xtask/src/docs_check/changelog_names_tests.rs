use super::changelog_names::{check, public_types};
use std::collections::BTreeSet;

const LIB: &str = "pub use api::{App, AppErr};\npub mod http {\n    pub use kxed_core::{Collection, MAX_BODY};\n}\npub mod plugins;\n";

const PLUGINS: &str =
    "pub mod seaorm {\n    pub use kxed_plugin_seaorm::{Found, RouteBinding};\n}\n";

const CHANGELOG: &str = "# Changelog\n\n## [Unreleased]\n\n### 破坏性变化\n\n- `App::removed` 删除，见 [x](docs/UPGRADING.md#x)。\n\n### 新增\n\n- `App::health_check(name, check)` 接进 `/readyz`。\n- handler 参数 `Found(note): Found<note::Entity>`，实体实现 `RouteBinding`；内部用 `Arc` 共享。\n- 列表返回 `Collection`，上限 `MAX_BODY`。\n\n### 修复\n\n- `App::fixed` 不再 panic。\n";

const GLOSSARY: &str = "# 术语表\n\n| 术语 | 定义 | 主文档 |\n| --- | --- | --- |\n| App::health_check | 就绪检查 | x |\n| Found、RouteBinding | 路由模型绑定 | x |\n";

const SPEC: &str = "# SPEC\n\n## 3. App 组合根\n\n| API | 用途 |\n|---|---|\n| `routes` | 路由 |\n\n| 模块 | 内容 |\n|---|---|\n| `kxed::http` | `Collection` |\n";

fn public() -> BTreeSet<String> {
    public_types(LIB, PLUGINS)
}

#[test]
fn public_types_are_the_facade_type_names_without_constants() {
    let expected: BTreeSet<String> = ["App", "AppErr", "Collection", "Found", "RouteBinding"]
        .into_iter()
        .map(str::to_owned)
        .collect();
    assert_eq!(public(), expected);
}

#[test]
fn names_found_in_the_glossary_or_spec_pass() {
    assert_eq!(
        check(CHANGELOG, GLOSSARY, SPEC, &public()),
        Vec::<String>::new()
    );
}

#[test]
fn an_app_method_missing_from_both_fails() {
    let glossary = GLOSSARY.replace("| App::health_check | 就绪检查 | x |\n", "");
    let failures = check(CHANGELOG, &glossary, SPEC, &public());
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(
        failures[0].contains("introduces `App::health_check`"),
        "{failures:#?}"
    );
    assert!(failures[0].starts_with("CHANGELOG.md:11:"), "{failures:#?}");
}

#[test]
fn an_app_method_in_the_spec_app_table_passes() {
    let glossary = GLOSSARY.replace("| App::health_check | 就绪检查 | x |\n", "");
    let spec = SPEC.replace(
        "| `routes` | 路由 |",
        "| `routes` | 路由 |\n| `health_check(name, check)` | 就绪检查 |",
    );
    assert_eq!(
        check(CHANGELOG, &glossary, &spec, &public()),
        Vec::<String>::new()
    );
}

#[test]
fn a_facade_type_missing_from_both_fails_once() {
    let glossary = GLOSSARY.replace("Found、RouteBinding", "RouteBinding");
    let failures = check(CHANGELOG, &glossary, SPEC, &public());
    assert_eq!(failures.len(), 1, "{failures:#?}");
    assert!(failures[0].contains("introduces `Found`"), "{failures:#?}");
}

#[test]
fn entries_outside_the_added_section_are_not_checked() {
    let changelog = CHANGELOG.replace("`App::health_check(name, check)`", "健康检查");
    let glossary = GLOSSARY.replace("| App::health_check | 就绪检查 | x |\n", "");
    assert_eq!(
        check(&changelog, &glossary, SPEC, &public()),
        Vec::<String>::new()
    );
}
