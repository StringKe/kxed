//! 从文档根目录读出站点发布的 Markdown：`nav.toml` 列出的文档与每个示例的 README。
//! 目录结构与仓库相同，本机直接读仓库，镜像里读复制出的同构目录。

use std::fs;
use std::io;
use std::path::Path;

/// 返回 `(仓库相对路径, 正文)`。导航里的文档缺一篇就报错，示例目录没有 README 时跳过。
pub fn collect<'a>(
    root: &Path,
    pages: impl IntoIterator<Item = &'a str>,
) -> io::Result<Vec<(String, String)>> {
    let mut found = Vec::new();
    for path in pages {
        let source = fs::read_to_string(root.join(path))
            .map_err(|error| io::Error::new(error.kind(), format!("{path}: {error}")))?;
        found.push((path.to_owned(), source));
    }
    let examples = root.join("examples");
    if examples.is_dir() {
        let mut names = Vec::new();
        for entry in fs::read_dir(&examples)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        names.sort();
        for name in names {
            let readme = examples.join(&name).join("README.md");
            if readme.is_file() {
                found.push((
                    format!("examples/{name}/README.md"),
                    fs::read_to_string(readme)?,
                ));
            }
        }
    }
    Ok(found)
}
