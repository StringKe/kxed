use super::loom_cfg::failures;
use std::path::Path;

#[test]
fn rejects_bare_cfg_loom_variants() {
    let lines = [
        "#[cfg(loom)]",
        "use loom::sync::Arc;",
        "#[cfg(all(test, loom))]",
        "mod m {}",
        "const X: bool = cfg!(not(loom));",
    ];
    let found = failures(Path::new("crates/kxed/src/sync.rs"), &lines);
    assert_eq!(found.len(), 3);
}

#[test]
fn accepts_kxed_loom_and_comments() {
    let lines = [
        "// 不用 cfg(loom)",
        "#[cfg(kxed_loom)]",
        "use loom::sync::Arc;",
        "#[cfg(all(test, kxed_loom))]",
        "mod loom_model {}",
        "#[cfg(not(kxed_loom))]",
        "use std::sync::Arc;",
    ];
    assert!(failures(Path::new("crates/kxed/src/sync.rs"), &lines).is_empty());
}
