use kxed_runtime::event::{Bytes, Event};
use kxed_runtime::fabric::Uid;
use kxed_runtime::task::testing::Submitted;
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};

type Entries<E> = Arc<Mutex<Vec<E>>>;

/// `ctx.broadcast` 与 `ctx.push` 的投递对象，与 Event 名和编码后的 payload 一起记下。
#[derive(Clone, PartialEq)]
enum Target {
    Topic(String),
    User(Uid),
}

type Delivered = (Target, &'static str, Bytes);

static DELIVERIES: RwLock<Option<Entries<Delivered>>> = RwLock::new(None);

/// 本进程准入成功的 Task 提交、已发布的 Event 与已投递的 broadcast、push，按发生顺序保存编码后的字节；Drop 时卸下记录器。
pub(super) struct Record {
    submitted: Entries<Submitted>,
    emitted: Entries<(&'static str, Bytes)>,
    delivered: Entries<Delivered>,
}

impl Record {
    pub(super) fn install() -> Self {
        let submitted = Entries::default();
        let emitted = Entries::default();
        let delivered = Entries::default();
        kxed_runtime::task::testing::record_submissions(Some(submission_recorder(&submitted)));
        kxed_runtime::event::testing::record_emissions(Some(recorder(&emitted)));
        *write_deliveries() = Some(delivered.clone());
        Self {
            submitted,
            emitted,
            delivered,
        }
    }

    pub(super) fn submissions(&self) -> Vec<Submitted> {
        lock_ignoring_poison(&self.submitted).clone()
    }

    pub(super) fn emitted<E: Event + DeserializeOwned>(&self) -> Vec<E> {
        lock_ignoring_poison(&self.emitted)
            .iter()
            .filter(|(name, _)| *name == E::NAME)
            .map(|(_, payload)| {
                decoded(
                    E::NAME,
                    kxed_runtime::event::decode_payload::<E>(&payload[..]),
                )
            })
            .collect()
    }

    pub(super) fn broadcasts<E: Event + DeserializeOwned>(&self, topic: &str) -> Vec<E> {
        self.delivered_to::<E>(&Target::Topic(topic.to_owned()))
    }

    pub(super) fn pushes<E: Event + DeserializeOwned>(&self, uid: Uid) -> Vec<E> {
        self.delivered_to::<E>(&Target::User(uid))
    }

    fn delivered_to<E: Event + DeserializeOwned>(&self, target: &Target) -> Vec<E> {
        lock_ignoring_poison(&self.delivered)
            .iter()
            .filter(|(to, name, _)| to == target && *name == E::NAME)
            .map(|(_, _, payload)| {
                decoded(
                    E::NAME,
                    kxed_runtime::event::decode_payload::<E>(&payload[..]),
                )
            })
            .collect()
    }

    /// 断言失败时按 JSON 列出 `name` 的记录，`E` 不必实现 `Debug`。
    pub(super) fn describe_emitted(&self, name: &str) -> String {
        let emitted = lock_ignoring_poison(&self.emitted);
        listed(
            emitted
                .iter()
                .filter(|(n, _)| *n == name)
                .map(|(_, payload)| payload),
        )
    }

    pub(super) fn describe_broadcasts(&self, topic: &str, name: &str) -> String {
        self.describe_delivered(&Target::Topic(topic.to_owned()), name)
    }

    pub(super) fn describe_pushes(&self, uid: &Uid, name: &str) -> String {
        self.describe_delivered(&Target::User(uid.clone()), name)
    }

    fn describe_delivered(&self, target: &Target, name: &str) -> String {
        let delivered = lock_ignoring_poison(&self.delivered);
        let payloads = delivered
            .iter()
            .filter(|(to, n, _)| to == target && *n == name)
            .map(|(_, _, payload)| payload);
        listed(payloads)
    }

    pub(super) fn has_emitted(&self) -> bool {
        !lock_ignoring_poison(&self.emitted).is_empty()
    }

    /// 全部类型的发布，每行写出 Event 名，`assert_nothing_emitted` 失败时用。
    pub(super) fn describe_all_emitted(&self) -> String {
        let emitted = lock_ignoring_poison(&self.emitted);
        lines(
            emitted
                .iter()
                .map(|(name, payload)| format!("{name} {}", json(payload))),
        )
    }

    pub(super) fn has_broadcast(&self) -> bool {
        lock_ignoring_poison(&self.delivered)
            .iter()
            .any(|(to, _, _)| matches!(to, Target::Topic(_)))
    }

    pub(super) fn has_pushed(&self) -> bool {
        lock_ignoring_poison(&self.delivered)
            .iter()
            .any(|(to, _, _)| matches!(to, Target::User(_)))
    }

    /// 全部 topic 或全部 uid 上的投递，每行写出目标与 Event 名。
    pub(super) fn describe_all_delivered(&self, topics: bool) -> String {
        let delivered = lock_ignoring_poison(&self.delivered);
        let entries = delivered.iter().filter_map(|(to, name, payload)| {
            let target = match to {
                Target::Topic(topic) if topics => format!("{topic:?}"),
                Target::User(uid) if !topics => format!("{:?}", String::from_utf8_lossy(&uid.0)),
                _ => return None,
            };
            Some(format!("{name} to {target} {}", json(payload)))
        });
        lines(entries)
    }
}

fn json(payload: &Bytes) -> String {
    let value = kxed_runtime::event::decode_payload::<serde_json::Value>(&payload[..]);
    value.map_or_else(
        || format!("<{} bytes>", payload.len()),
        |value| value.to_string(),
    )
}

fn listed<'a>(payloads: impl Iterator<Item = &'a Bytes>) -> String {
    lines(payloads.map(json))
}

fn lines(entries: impl Iterator<Item = String>) -> String {
    let lines: String = entries.map(|entry| format!("\n  {entry}")).collect();
    if lines.is_empty() {
        "none".to_owned()
    } else {
        lines
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        kxed_runtime::task::testing::record_submissions(None);
        kxed_runtime::event::testing::record_emissions(None);
        *write_deliveries() = None;
    }
}

/// `ctx.broadcast` 投递成功后调用，没有成员加入 topic 时同样记录。
pub(crate) fn record_broadcast(topic: &str, name: &'static str, payload: &Bytes) {
    deliver(|| (Target::Topic(topic.to_owned()), name, payload.clone()));
}

/// `ctx.push` 成功后调用，对方离线的 `Ok(false)` 同样记录。
pub(crate) fn record_push(uid: &Uid, name: &'static str, payload: &Bytes) {
    deliver(|| (Target::User(uid.clone()), name, payload.clone()));
}

fn deliver(entry: impl FnOnce() -> Delivered) {
    let entries = DELIVERIES
        .read()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if let Some(entries) = entries {
        lock_ignoring_poison(&entries).push(entry());
    }
}

fn write_deliveries() -> std::sync::RwLockWriteGuard<'static, Option<Entries<Delivered>>> {
    DELIVERIES.write().unwrap_or_else(PoisonError::into_inner)
}

fn recorder(
    entries: &Entries<(&'static str, Bytes)>,
) -> kxed_runtime::event::testing::EmissionRecorder {
    let entries = entries.clone();
    Arc::new(move |name: &'static str, payload: &Bytes| {
        lock_ignoring_poison(&entries).push((name, payload.clone()));
    })
}

fn submission_recorder(
    entries: &Entries<Submitted>,
) -> kxed_runtime::task::testing::SubmissionRecorder {
    let entries = entries.clone();
    Arc::new(move |submitted: &Submitted| {
        lock_ignoring_poison(&entries).push(submitted.clone());
    })
}

pub(super) fn decoded<T>(name: &str, value: Option<T>) -> T {
    value.unwrap_or_else(|| panic!("a recorded {name} does not decode"))
}

fn lock_ignoring_poison<E>(entries: &Mutex<Vec<E>>) -> MutexGuard<'_, Vec<E>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}
