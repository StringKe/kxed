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
    /// 打开当前周期的文件后按 `max_files` 删掉本 binary 最早的日志，之后每跨一个 UTC 日再删一次。
    pub(super) fn appender(&self, max_files: usize) -> Result<PrunedAppender, LoggingError> {
        if max_files == 0 {
            return Err(LoggingError::File(
                "Logging::max_files must be at least 1".to_owned(),
            ));
        }
        let rotation = match self.rotation {
            LogRotation::Daily => Rotation::DAILY,
        };
        let stem = file_prefix();
        let inner = RollingFileAppender::builder()
            .rotation(rotation)
            .filename_prefix(&stem)
            .filename_suffix("log")
            .build(&self.directory)
            .map_err(|error| {
                LoggingError::File(format!(
                    "log directory {} cannot be written: {error}",
                    self.directory.display()
                ))
            })?;
        let mut appender = PrunedAppender {
            inner,
            directory: self.directory.clone(),
            stem,
            max_files,
            day: utc_day(),
        };
        appender.prune();
        Ok(appender)
    }
}

/// tracing-appender 的裁剪按 `starts_with(prefix)` 匹配，binary `app` 会删掉 `app-worker` 的日志；
/// 这里只认 `<stem>.<YYYY-MM-DD>.log`。
pub(super) struct PrunedAppender {
    inner: RollingFileAppender,
    directory: PathBuf,
    stem: String,
    max_files: usize,
    day: u64,
}

impl PrunedAppender {
    fn prune(&mut self) {
        let entries = match std::fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) => return eprintln!("kxed cannot list the log directory: {error}"),
        };
        let mut owned: Vec<_> = entries
            .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
            .filter(|name| is_own_log(name, &self.stem))
            .collect();
        owned.sort();
        let excess = owned.len().saturating_sub(self.max_files);
        for name in &owned[..excess] {
            if let Err(error) = std::fs::remove_file(self.directory.join(name)) {
                eprintln!("kxed cannot remove the old log file {name}: {error}");
            }
        }
    }
}

impl std::io::Write for PrunedAppender {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        let written = self.inner.write(bytes)?;
        let today = utc_day();
        if today != self.day {
            self.day = today;
            self.prune();
        }
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn is_own_log(name: &str, stem: &str) -> bool {
    let date = name
        .strip_prefix(stem)
        .and_then(|rest| rest.strip_prefix('.'))
        .and_then(|rest| rest.strip_suffix(".log"));
    date.is_some_and(|date| {
        date.len() == 10
            && date.bytes().enumerate().all(|(at, byte)| {
                if at == 4 || at == 7 {
                    byte == b'-'
                } else {
                    byte.is_ascii_digit()
                }
            })
    })
}

fn utc_day() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs() / 86_400)
}

/// 前缀取可执行文件名：同一目录里不同 binary 的日志各自裁剪，互不删除。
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
        let others = [
            directory.path().join("other.2026-01-01.log"),
            directory
                .path()
                .join(format!("{prefix}-worker.2026-01-01.log")),
            directory.path().join(format!("{prefix}.notes.log")),
        ];
        for other in &others {
            std::fs::write(other, "kept").unwrap();
        }
        let logging = Logging::new()
            .file(directory.path(), LogRotation::Daily)
            .max_files(2);
        let (_writer, worker) = logging.writer().unwrap();
        drop(worker);
        let kept = log_files(directory.path());
        let newest = format!("{prefix}.2026-01-04.log");
        assert_eq!(
            kept.len(),
            3,
            "two dated files and the notes file: {kept:?}"
        );
        assert!(kept.contains(&newest), "{kept:?}");
        for other in &others {
            assert!(
                other.exists(),
                "{} belongs to another binary or is not a log",
                other.display()
            );
        }
    }

    #[test]
    fn log_file_names_match_only_this_binary_and_a_date() {
        assert!(is_own_log("app.2026-01-04.log", "app"));
        for name in [
            "app-worker.2026-01-04.log",
            "app.notes.log",
            "app.2026-1-04.log",
            "app.2026-01-04.txt",
            "apps.2026-01-04.log",
        ] {
            assert!(!is_own_log(name, "app"), "{name}");
        }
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
