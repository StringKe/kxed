//! 从文档根目录读出站点发布的 Markdown：`nav.toml` 列出的文档与每个示例的 README。
//! 目录结构与仓库相同，本机直接读仓库，镜像里读复制出的同构目录。

use std::fs;
use std::io;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct SourceFile {
    pub path: String,
    pub content: String,
    pub lastmod: Option<String>,
}

/// 返回仓库相对路径、正文与文件最后修改日期（`YYYY-MM-DD`）。导航里的文档缺一篇就报错，示例目录没有 README 时跳过。
pub fn collect<'a>(
    root: &Path,
    pages: impl IntoIterator<Item = &'a str>,
) -> io::Result<Vec<SourceFile>> {
    let mut found = Vec::new();
    for path in pages {
        let full = root.join(path);
        let content = fs::read_to_string(&full)
            .map_err(|error| io::Error::new(error.kind(), format!("{path}: {error}")))?;
        let lastmod = modified_date(&full);
        found.push(SourceFile {
            path: path.to_owned(),
            content,
            lastmod,
        });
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
                let lastmod = modified_date(&readme);
                found.push(SourceFile {
                    path: format!("examples/{name}/README.md"),
                    content: fs::read_to_string(readme)?,
                    lastmod,
                });
            }
        }
    }
    Ok(found)
}

fn modified_date(path: &Path) -> Option<String> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(format_utc_date(modified))
}

fn format_utc_date(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let days = secs.div_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    format!("{year:04}-{month:02}-{day:02}")
}

fn civil_from_days(days_since_epoch: i64) -> (i64, u32, u32) {
    let z = days_since_epoch + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(m <= 2);
    (year, m as u32, d as u32)
}
