use std::path::Path;

const FORBIDDEN_EXTENSIONS: &[&str] = &["py", "rb"];

/// 仓库自动化统一用 Rust `xtask`，禁止引入 Python 或 Ruby 脚手架。
pub fn failures(path: &Path) -> Vec<String> {
    let Some(ext) = path.extension().and_then(|value| value.to_str()) else {
        return Vec::new();
    };
    if FORBIDDEN_EXTENSIONS.contains(&ext) {
        return vec![format!(
            "{}:1: repository automation must use Rust xtask; Python and Ruby scaffolds are forbidden",
            path.display()
        )];
    }
    Vec::new()
}
