use super::ConfigError;
use config::builder::DefaultState;
use config::{Config, ConfigBuilder, File, FileFormat, Source, Value, ValueKind};
use std::path::{Path, PathBuf};
use walkdir::{DirEntry, WalkDir};

#[derive(Clone, Debug)]
struct NamespacedSource {
    namespace: String,
    source: Config,
}

impl Source for NamespacedSource {
    fn clone_into_box(&self) -> Box<dyn Source + Send + Sync> {
        Box::new(self.clone())
    }

    fn collect(&self) -> Result<config::Map<String, Value>, config::ConfigError> {
        let mut values = config::Map::new();
        let nested = Value::new(None, ValueKind::Table(self.source.collect()?));
        values.insert(self.namespace.clone(), nested);
        Ok(values)
    }
}

pub(crate) fn add_config_files(
    mut builder: ConfigBuilder<DefaultState>,
    directory: &Path,
    selected: bool,
    environment: &str,
) -> Result<ConfigBuilder<DefaultState>, ConfigError> {
    // 显式选择的目录拼错时静默跳过会让进程带着默认值（如本机 SQLite）起来，只有默认 `config` 允许缺席。
    if selected && !directory.is_dir() {
        return Err(ConfigError::MissingConfigDir {
            path: directory.to_path_buf(),
        });
    }
    if !directory.exists() {
        return Ok(builder);
    }
    let environment_dir = directory.join("environments").join(environment);
    for path in toml_files(directory)? {
        let relative = path
            .strip_prefix(directory)
            .expect("path is below config root");
        if !relative.starts_with("environments") {
            builder = add_file(builder, &path, relative)?;
        }
    }
    if environment_dir.is_dir() {
        for path in toml_files(&environment_dir)? {
            let relative = path
                .strip_prefix(&environment_dir)
                .expect("path is below environment root");
            builder = add_file(builder, &path, relative)?;
        }
    }
    Ok(builder)
}

fn add_file(
    builder: ConfigBuilder<DefaultState>,
    path: &Path,
    relative: &Path,
) -> Result<ConfigBuilder<DefaultState>, ConfigError> {
    let source = Config::builder()
        .add_source(File::from(path).format(FileFormat::Toml).required(true))
        .build()
        .map_err(|error| ConfigError::ConfigFile {
            path: path.to_path_buf(),
            message: super::error::sanitized(&error),
        })?;
    Ok(builder.add_source(NamespacedSource {
        namespace: namespace(relative)?,
        source,
    }))
}

fn toml_files(directory: &Path) -> Result<Vec<PathBuf>, ConfigError> {
    let mut files = Vec::new();
    let entries = WalkDir::new(directory)
        .follow_links(true)
        .into_iter()
        .filter_entry(|entry| entry.depth() == 0 || !is_hidden(entry));
    for entry in entries {
        let entry = entry.map_err(|error| ConfigError::Read {
            path: error.path().unwrap_or(directory).to_path_buf(),
            source: error.into(),
        })?;
        if entry.file_type().is_file() && entry.path().extension().is_some_and(|ext| ext == "toml")
        {
            files.push(entry.into_path());
        }
    }
    files.sort();
    Ok(files)
}

// Kubernetes 投影卷把同一份数据放在 `..data` 与 `..<时间戳>` 下，顶层 key 是指向它们的 symlink。
fn is_hidden(entry: &DirEntry) -> bool {
    entry.file_name().as_encoded_bytes().starts_with(b".")
}

fn namespace(relative: &Path) -> Result<String, ConfigError> {
    let mut parts = relative
        .parent()
        .into_iter()
        .flat_map(Path::components)
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    let stem = relative
        .file_stem()
        .and_then(|stem| stem.to_str())
        .ok_or_else(|| ConfigError::InvalidPath(relative.display().to_string()))?;
    parts.push(stem.to_string());
    let path = parts.join(".");
    super::loader::validate_path(&path)?;
    Ok(path)
}
