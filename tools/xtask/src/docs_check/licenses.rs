//! `third_party/` 的副本随应用的 git 依赖一起分发，MIT 与 Apache-2.0 都要求随附许可证正文；
//! 上游发布包里的许可证可能只是指向上游仓库根的相对路径，`cargo deny` 只看 manifest 的 license 字段发现不了。

use super::Tracked;
use anyhow::{Context, Result};
use std::path::Path;

const ROOT: &str = "third_party";
/// 一行相对路径远小于此，最短的 MIT 正文也远大于此。
const MIN_LICENSE_BYTES: u64 = 200;

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let mut copies = Vec::new();
    for name in tracked.child_dirs(ROOT) {
        let directory = format!("{ROOT}/{name}");
        if !tracked.is_file(&format!("{directory}/Cargo.toml")) {
            continue;
        }
        let mut licenses = Vec::new();
        for file in tracked.files_in(&directory) {
            if file.starts_with("LICENSE") {
                let path = format!("{directory}/{file}");
                let size = std::fs::metadata(root.join(&path))
                    .with_context(|| format!("could not stat {path}"))?
                    .len();
                licenses.push((file, size));
            }
        }
        copies.push((directory, licenses));
    }
    Ok(check(&copies))
}

/// `copies` 是副本目录与其中 `LICENSE*` 文件的（文件名, 字节数）。
pub(super) fn check(copies: &[(String, Vec<(String, u64)>)]) -> Vec<String> {
    copies
        .iter()
        .filter(|(_, licenses)| !licenses.iter().any(|(_, size)| *size > MIN_LICENSE_BYTES))
        .map(|(directory, licenses)| {
            let found: Vec<String> = licenses
                .iter()
                .map(|(file, size)| format!("{file} ({size} bytes)"))
                .collect();
            format!(
                "{directory}: no LICENSE* file longer than {MIN_LICENSE_BYTES} bytes (found: {}); copy the upstream license text into the copy",
                if found.is_empty() { "none".to_owned() } else { found.join(", ") }
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::check;

    fn copy(directory: &str, licenses: &[(&str, u64)]) -> (String, Vec<(String, u64)>) {
        let licenses = licenses
            .iter()
            .map(|(file, size)| ((*file).to_owned(), *size))
            .collect();
        (directory.to_owned(), licenses)
    }

    #[test]
    fn a_copy_with_one_full_license_text_passes() {
        let copies = [copy(
            "third_party/fred",
            &[("LICENSE-APACHE", 11_000), ("LICENSE-MIT", 14)],
        )];
        assert!(check(&copies).is_empty());
    }

    #[test]
    fn license_files_holding_only_a_relative_path_fail() {
        let copies = [copy(
            "third_party/sqlx-core",
            &[("LICENSE-APACHE", 17), ("LICENSE-MIT", 14)],
        )];
        let failures = check(&copies);
        assert_eq!(failures.len(), 1);
        assert!(
            failures[0].starts_with("third_party/sqlx-core:"),
            "{failures:?}"
        );
        assert!(
            failures[0].contains("LICENSE-MIT (14 bytes)"),
            "{failures:?}"
        );
    }

    #[test]
    fn a_copy_without_any_license_file_fails() {
        let failures = check(&[copy("third_party/chitchat", &[])]);
        assert_eq!(failures.len(), 1);
        assert!(failures[0].contains("found: none"), "{failures:?}");
    }
}
