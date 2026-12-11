use super::scaffolds::failures;
use std::path::Path;

#[test]
fn rejects_python_and_ruby_scaffolds() {
    assert_eq!(failures(Path::new("tools/gen.py")).len(), 1);
    assert_eq!(failures(Path::new("scripts/release.rb")).len(), 1);
}

#[test]
fn accepts_rust_and_shell_files() {
    assert!(failures(Path::new("tools/xtask/src/main.rs")).is_empty());
    assert!(failures(Path::new("deploy/compose/validate.sh")).is_empty());
}
