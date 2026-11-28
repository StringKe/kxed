//! `third_party/` 的副本与 `*/assets/vendor/` 的浏览器构建随应用的 git 依赖一起分发，MIT 与 Apache-2.0 都要求随附许可证正文；
//! 上游发布包里的许可证可能只是相对路径或干脆没有，`cargo deny` 只看 manifest 的 license 字段，也看不到 JS 资产。

use super::Tracked;
use anyhow::{Context, Result};
use std::collections::BTreeSet;
use std::path::Path;

const ROOT: &str = "third_party";
const VENDOR: &str = "/assets/vendor/";
/// 一行相对路径远小于此，最短的 MIT 正文也远大于此。
const MIN_LICENSE_BYTES: u64 = 200;

pub(super) fn run(root: &Path, tracked: &Tracked) -> Result<Vec<String>> {
    let copies = tracked
        .child_dirs(ROOT)
        .into_iter()
        .map(|name| format!("{ROOT}/{name}"))
        .filter(|directory| tracked.is_file(&format!("{directory}/Cargo.toml")));
    let mut directories: Vec<String> = copies.collect();
    directories.extend(vendor_dirs(tracked.files()));
    let mut found = Vec::new();
    for directory in directories {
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
        found.push((directory, licenses));
    }
    Ok(check(&found))
}

/// 含有 `/assets/vendor/` 的路径截到 `assets/vendor` 为止，每个目录只算一次。
pub(super) fn vendor_dirs<'a>(files: impl Iterator<Item = &'a str>) -> BTreeSet<String> {
    files
        .filter_map(|file| {
            let at = file.find(VENDOR)?;
            Some(file[..at + VENDOR.len() - 1].to_owned())
        })
        .collect()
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
                "{directory}: no LICENSE* file longer than {MIN_LICENSE_BYTES} bytes (found: {}); copy the upstream license text into this directory",
                if found.is_empty() { "none".to_owned() } else { found.join(", ") }
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::{check, vendor_dirs};

    #[test]
    fn each_vendor_directory_is_listed_once() {
        let files = [
            "plugins/openapi/assets/vendor/scalar-api-reference.js",
            "plugins/openapi/assets/vendor/README.md",
            "plugins/livecell/sdui/assets/vendor/prism.min.js",
            "plugins/livecell/sdui/assets/style.css",
        ];
        let dirs: Vec<String> = vendor_dirs(files.into_iter()).into_iter().collect();
        assert_eq!(
            dirs,
            [
                "plugins/livecell/sdui/assets/vendor",
                "plugins/openapi/assets/vendor"
            ]
        );
    }

    #[test]
    fn a_vendor_directory_without_a_license_fails() {
        let failures = check(&[copy("plugins/openapi/assets/vendor", &[])]);
        assert_eq!(failures.len(), 1);
        assert!(
            failures[0].starts_with("plugins/openapi/assets/vendor:"),
            "{failures:?}"
        );
    }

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
