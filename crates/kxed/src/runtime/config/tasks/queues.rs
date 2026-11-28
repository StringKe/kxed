use kxed_runtime::task::{QueueSettings, TaskSettings};
use std::collections::BTreeMap;

/// `tasks.queues`：声明过的队列自动存在，`default_concurrency` 是它们的缺省并发，`<name>.concurrency` 单独改某个队列；名字与并发的合法性由 `TaskSettings::validate` 统一判定。
pub(super) struct QueuesSection {
    default_concurrency: Option<usize>,
    named: BTreeMap<String, QueueSection>,
}

/// 逐键按目标类型取值，不用 `serde(flatten)`：flatten 先缓冲成无类型值，环境变量给的数字文本就丢了类型提示。
impl<'de> serde::Deserialize<'de> for QueuesSection {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Queues;

        impl<'de> serde::de::Visitor<'de> for Queues {
            type Value = QueuesSection;

            fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str("a table of task queues")
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<QueuesSection, A::Error> {
                let mut queues = QueuesSection {
                    default_concurrency: None,
                    named: BTreeMap::new(),
                };
                while let Some(name) = map.next_key::<String>()? {
                    if name == "default_concurrency" {
                        queues.default_concurrency = Some(map.next_value()?);
                    } else {
                        queues.named.insert(name, map.next_value()?);
                    }
                }
                Ok(queues)
            }
        }

        deserializer.deserialize_map(Queues)
    }
}

#[derive(serde::Deserialize)]
struct QueueSection {
    concurrency: usize,
    #[serde(default = "consumed")]
    consume: bool,
}

const fn consumed() -> bool {
    true
}

pub(super) fn apply(queues: &QueuesSection, settings: &mut TaskSettings) {
    settings.queues_default_concurrency = queues.default_concurrency;
    settings.queues = queues
        .named
        .iter()
        .map(|(name, queue)| {
            QueueSettings::new(name.clone(), queue.concurrency).with_consume(queue.consume)
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use crate::runtime::RuntimeConfig;
    use kxed_core::ConfigLoader;
    use kxed_runtime::task::QueueSettings;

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

    /// `default_concurrency` 是声明队列的缺省并发，不会被当成一个叫这个名字的队列。
    #[test]
    fn default_concurrency_sets_the_declared_queue_default() {
        let repository = ConfigLoader::testing()
            .with_override("tasks.queues.default_concurrency", 3)
            .unwrap()
            .load()
            .unwrap();
        let settings = RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task;
        assert_eq!(settings.queues_default_concurrency, Some(3));
        assert!(settings.queues.is_empty());
    }

    fn routes(root: &std::path::Path, files: bool, dotenv: bool) -> Vec<(String, String)> {
        let repository = ConfigLoader::testing()
            .root(root)
            .read_files(files)
            .read_dotenv(dotenv)
            .load()
            .unwrap();
        let settings = RuntimeConfig::from_repository(repository)
            .unwrap()
            .into_parts()
            .task;
        settings.routes.into_iter().collect()
    }

    /// `tasks.routes` 按默认值、`config/tasks.toml`、`KXED__` 环境变量的顺序覆盖；默认不改投。
    #[test]
    fn routes_follow_source_precedence() {
        let root = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(root.path().join("config")).unwrap();
        std::fs::write(
            root.path().join("config/tasks.toml"),
            "[routes]\nreport = \"bulk\"\n\"mail.send\" = \"mail\"\n",
        )
        .unwrap();
        std::fs::write(
            root.path().join(".env"),
            "KXED__TASKS__ROUTES__REPORT=reports\n",
        )
        .unwrap();
        let pair = |task: &str, queue: &str| (task.to_owned(), queue.to_owned());
        assert!(routes(root.path(), false, false).is_empty());
        assert_eq!(
            routes(root.path(), true, false),
            [pair("mail.send", "mail"), pair("report", "bulk")]
        );
        assert_eq!(
            routes(root.path(), true, true),
            [pair("mail.send", "mail"), pair("report", "reports")]
        );
    }

    /// 目标队列名不合法时按公开键拒绝启动，错误不回显配置值。
    #[test]
    fn invalid_routes_fail_closed_without_echoing_values() {
        for value in ["bad queue", ""] {
            let error = rejection("tasks.routes.report", value);
            assert!(error.contains("routes queue names must be"), "{error}");
            if !value.is_empty() {
                assert!(!error.contains(value), "{error}");
            }
        }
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
