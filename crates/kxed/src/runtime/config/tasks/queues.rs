use kxed_task::QueueSettings;
use std::collections::BTreeMap;

/// `tasks.queues.<name>`：名字与并发的合法性由 `TaskSettings::validate` 统一判定。
#[derive(serde::Deserialize)]
pub(super) struct QueueSection {
    concurrency: usize,
    #[serde(default = "consumed")]
    consume: bool,
}

const fn consumed() -> bool {
    true
}

pub(super) fn settings(queues: &BTreeMap<String, QueueSection>) -> Vec<QueueSettings> {
    queues
        .iter()
        .map(|(name, queue)| {
            QueueSettings::new(name.clone(), queue.concurrency).with_consume(queue.consume)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::{ConfigLoader, RuntimeConfig};
    use kxed_task::QueueSettings;

    fn loaded(root: &std::path::Path, files: bool, dotenv: bool) -> Vec<QueueSettings> {
        let repository = ConfigLoader::testing()
            .root(root)
            .read_files(files)
            .read_dotenv(dotenv)
            .load()
            .unwrap();
        RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task
            .queues
    }

    fn rejection(key: &str, value: &str) -> String {
        let repository = ConfigLoader::testing()
            .with_override(key, value)
            .unwrap()
            .load()
            .unwrap();
        match RuntimeConfig::from_repository(repository) {
            Ok(_) => panic!("{key} 越界必须在读取配置时 fail-closed"),
            Err(error) => error.to_string(),
        }
    }

    /// 队列按默认值、`config/tasks.toml`、`KXED__` 环境变量的顺序覆盖；默认没有队列。
    #[test]
    fn queues_follow_source_precedence() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        std::fs::write(
            root.path().join("config/tasks.toml"),
            "[queues.reports]\nconcurrency = 4\n[queues.mail]\nconcurrency = 2\nconsume = false\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join(".env"),
            "KXED__TASKS__QUEUES__REPORTS__CONCURRENCY=3\n",
        )
        .unwrap();
        assert!(loaded(root.path(), false, false).is_empty());
        let mail = QueueSettings::new("mail", 2).with_consume(false);
        assert_eq!(
            loaded(root.path(), true, false),
            [mail.clone(), QueueSettings::new("reports", 4)]
        );
        assert_eq!(
            loaded(root.path(), true, true),
            [mail, QueueSettings::new("reports", 3)]
        );
    }

    /// 并发超过 `tasks.concurrency` 或为 0 时按公开键拒绝启动，错误不回显配置值。
    #[test]
    fn queue_concurrency_out_of_range_fails_closed_without_echoing_values() {
        for value in ["0", "65"] {
            let error = rejection("tasks.queues.reports.concurrency", value);
            assert!(
                error.contains("queues concurrency must be in 1..=concurrency"),
                "{error}"
            );
            assert!(!error.contains(&format!(" {value}")), "{error}");
        }
    }
}
