use super::ConfigError;
use config::builder::DefaultState;
use config::{Config, ConfigBuilder, File, FileFormat, Source, Value, ValueKind};
use std::fs;
use std::io;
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

/// 读取文件层时实际用到的目录与文件，`files` 按合并顺序排列。
#[derive(Default)]
pub(crate) struct LayerReport {
    pub(crate) config_dir: Option<PathBuf>,
    pub(crate) environment_found: bool,
    pub(crate) files: Vec<PathBuf>,
}

pub(crate) fn add_config_files(
    mut builder: ConfigBuilder<DefaultState>,
    directory: &Path,
    selected: bool,
    environment: &str,
) -> Result<(ConfigBuilder<DefaultState>, LayerReport), ConfigError> {
    let mut report = LayerReport::default();
    // 显式选择的目录拼错时静默跳过会让进程带着默认值（如本机 SQLite）起来，只有默认 `config` 允许缺席。
    let exists = present(directory)?;
    if selected && !(exists && directory.is_dir()) {
        return Err(ConfigError::MissingConfigDir {
            path: directory.to_path_buf(),
        });
    }
    if !exists {
        return Ok((builder, report));
    }
    report.config_dir = Some(directory.to_path_buf());
    let environment_dir = directory.join("environments").join(environment);
    builder = add_layer(builder, directory, &mut report.files, |relative| {
        !relative.starts_with("environments")
    })?;
    if present(&environment_dir)? && environment_dir.is_dir() {
        report.environment_found = true;
        builder = add_layer(builder, &environment_dir, &mut report.files, |_| true)?;
    }
    Ok((builder, report))
}

/// 只有 NotFound 算缺席：EIO、EACCES、ESTALE 时跳过会让进程带默认值启动。不跟随 symlink，悬空链接留给读取时报错。
pub(crate) fn present(path: &Path) -> Result<bool, ConfigError> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(source) => Err(ConfigError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

/// 同层内 namespace 段数少的文件先合并，`x/<子>.toml` 因而覆盖 `x.toml` 里的同名子表。
fn add_layer(
    mut builder: ConfigBuilder<DefaultState>,
    root: &Path,
    read: &mut Vec<PathBuf>,
    include: impl Fn(&Path) -> bool,
) -> Result<ConfigBuilder<DefaultState>, ConfigError> {
    let mut files = Vec::new();
    for path in toml_files(root)? {
        let relative = path.strip_prefix(root).expect("path is below layer root");
        if include(relative) {
            files.push((namespace(relative)?, path));
        }
    }
    files.sort_by(|(left, left_path), (right, right_path)| {
        let depth = |namespace: &str| namespace.split('.').count();
        (depth(left), left_path).cmp(&(depth(right), right_path))
    });
    for (namespace, path) in files {
        builder = add_file(builder, &path, namespace)?;
        read.push(path);
    }
    Ok(builder)
}

fn add_file(
    builder: ConfigBuilder<DefaultState>,
    path: &Path,
    namespace: String,
) -> Result<ConfigBuilder<DefaultState>, ConfigError> {
    let source = Config::builder()
        .add_source(File::from(path).format(FileFormat::Toml).required(true))
        .build()
        .map_err(|error| file_error(path, error))?;
    Ok(builder.add_source(NamespacedSource { namespace, source }))
}

/// config-rs 把读文件的 io 错误包成 `Foreign`；降型回 io::Error 才能保留 errno，不被报成文件内容无效。
fn file_error(path: &Path, error: config::ConfigError) -> ConfigError {
    let error = match error {
        config::ConfigError::Foreign(cause) => match cause.downcast::<io::Error>() {
            Ok(source) => {
                return ConfigError::Read {
                    path: path.to_path_buf(),
                    source: *source,
                };
            }
            Err(cause) => config::ConfigError::Foreign(cause),
        },
        error => error,
    };
    ConfigError::ConfigFile {
        path: path.to_path_buf(),
        message: super::error::file_diagnostic(path, &error),
    }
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
