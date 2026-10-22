use super::LoggingError;
use std::path::PathBuf;
use tracing_appender::rolling::{RollingFileAppender, Rotation};

pub(super) const DEFAULT_MAX_FILES: usize = 7;

/// [`Logging::file`](super::Logging::file) 的滚动周期。按大小滚动与压缩不做。
#[non_exhaustive]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogRotation {
    /// 每天 UTC 零点换一个文件，文件名 `<可执行文件名>.<YYYY-MM-DD>.log`。
    Daily,
}

#[derive(Debug)]
pub(super) struct FileOutput {
    pub(super) directory: PathBuf,
    pub(super) rotation: LogRotation,
}

impl FileOutput {
    /// 建出 appender 时先按 `max_files` 删掉最旧的同名前缀文件，再打开当前周期的文件。
    pub(super) fn appender(&self, max_files: usize) -> Result<RollingFileAppender, LoggingError> {
        if max_files == 0 {
            return Err(LoggingError::File(
                "Logging::max_files must be at least 1".to_owned(),
            ));
        }
        let rotation = match self.rotation {
            LogRotation::Daily => Rotation::DAILY,
        };
        RollingFileAppender::builder()
            .rotation(rotation)
            .filename_prefix(file_prefix())
            .filename_suffix("log")
            .max_log_files(max_files)
            .build(&self.directory)
            .map_err(|error| {
                LoggingError::File(format!(
                    "log directory {} cannot be written: {error}",
                    self.directory.display()
                ))
            })
    }
}

/// 前缀取可执行文件名：同一目录里不同 binary 的日志按前缀各自裁剪，互不删除。
fn file_prefix() -> String {
    std::env::current_exe()
        .ok()
        .and_then(|path| Some(path.file_stem()?.to_string_lossy().into_owned()))
        .unwrap_or_else(|| "app".to_owned())
}

#[cfg(test)]
mod tests {
    use super::super::{filtered_layers, LogFormat, Logging};
    use super::*;
    use tracing_subscriber::layer::SubscriberExt as _;

    fn log_files(directory: &std::path::Path) -> Vec<String> {
        let prefix = format!("{}.", file_prefix());
        let mut names: Vec<_> = std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.starts_with(&prefix) && name.ends_with(".log"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn log_file_receives_the_lines_through_the_lossy_writer() {
        let directory = tempfile::tempdir().unwrap();
        let logging = Logging::new().file(directory.path().join("logs"), LogRotation::Daily);
        let (writer, worker) = logging.writer().expect("log directory is created");
        let layers = filtered_layers("info", LogFormat::Text, writer, Vec::new()).unwrap();
        tracing::subscriber::with_default(tracing_subscriber::registry().with(layers), || {
            tracing::info!("written to the log file");
        });
        drop(worker);
        let files = log_files(&directory.path().join("logs"));
        assert_eq!(files.len(), 1, "{files:?}");
        let text = std::fs::read_to_string(directory.path().join("logs").join(&files[0])).unwrap();
        assert!(text.contains("written to the log file"), "{text}");
    }

    #[test]
    fn log_file_keeps_at_most_max_files_including_the_current_one() {
        let directory = tempfile::tempdir().unwrap();
        let prefix = file_prefix();
        for day in ["2026-01-01", "2026-01-02", "2026-01-03", "2026-01-04"] {
            std::fs::write(directory.path().join(format!("{prefix}.{day}.log")), day).unwrap();
        }
        let other = directory.path().join("other.2026-01-01.log");
        std::fs::write(&other, "kept").unwrap();
        let logging = Logging::new()
            .file(directory.path(), LogRotation::Daily)
            .max_files(2);
        let (_writer, worker) = logging.writer().unwrap();
        drop(worker);
        assert_eq!(log_files(directory.path()).len(), 2);
        assert!(other.exists(), "files of another binary are not pruned");
    }

    #[test]
    fn log_file_in_an_unusable_directory_or_with_zero_max_files_fails() {
        let directory = tempfile::tempdir().unwrap();
        let blocker = directory.path().join("not-a-directory");
        std::fs::write(&blocker, "").unwrap();
        let rejected = |logging: Logging| match logging.writer() {
            Ok(_) => panic!("{logging:?} must not open a log file"),
            Err(error) => error,
        };
        let unwritable = Logging::new().file(blocker.join("logs"), LogRotation::Daily);
        let error = rejected(unwritable);
        assert!(
            matches!(&error, LoggingError::File(message) if message.contains("cannot be written")),
            "{error}"
        );
        let zero = Logging::new()
            .file(directory.path(), LogRotation::Daily)
            .max_files(0);
        let error = rejected(zero);
        assert!(
            error.to_string().contains("max_files must be at least 1"),
            "{error}"
        );
    }
}
