use crate::{CatalogBuilder, I18nError, Locale};
use std::fs;
use std::path::Path;

/// 读取 `<dir>/<locale>/*.ftl`：子目录名是语言标签，同一 locale 的多份文件按文件名顺序加入。
/// 其余文件与非 `.ftl` 后缀被忽略；子目录名不是合法标签时整体失败，不悄悄漏掉一种语言。
pub fn load_dir(dir: &Path) -> Result<CatalogBuilder, I18nError> {
    let mut builder = CatalogBuilder::default();
    for locale_dir in sorted_entries(dir)? {
        if !locale_dir.is_dir() {
            continue;
        }
        let tag = locale_dir
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(|| I18nError::InvalidLocale(locale_dir.display().to_string()))?
            .to_owned();
        Locale::parse(&tag)?;
        for file in sorted_entries(&locale_dir)? {
            if file.extension().is_none_or(|extension| extension != "ftl") || !file.is_file() {
                continue;
            }
            let source = fs::read_to_string(&file).map_err(|error| io_error(&file, &error))?;
            builder = builder.add_ftl(&tag, source)?;
        }
    }
    Ok(builder)
}

fn sorted_entries(dir: &Path) -> Result<Vec<std::path::PathBuf>, I18nError> {
    let mut entries = fs::read_dir(dir)
        .map_err(|error| io_error(dir, &error))?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| io_error(dir, &error))?;
    entries.sort();
    Ok(entries)
}

fn io_error(path: &Path, error: &std::io::Error) -> I18nError {
    I18nError::Io {
        path: path.display().to_string(),
        message: error.to_string(),
    }
}
