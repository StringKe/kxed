use kxed_event::{Bytes, Event};
use kxed_task::TaskSpec;
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex, PoisonError};

type Entries = Arc<Mutex<Vec<(&'static str, Bytes)>>>;

/// 本进程准入成功的 Task 输入与已发布的 Event，按发生顺序保存编码后的字节；Drop 时卸下记录器。
pub(super) struct Record {
    submitted: Entries,
    emitted: Entries,
}

impl Record {
    pub(super) fn install() -> Self {
        let submitted = Entries::default();
        let emitted = Entries::default();
        kxed_task::testing::record_submissions(Some(submission_recorder(&submitted)));
        kxed_event::testing::record_emissions(Some(recorder(&emitted)));
        Self { submitted, emitted }
    }

    pub(super) fn submitted<T: TaskSpec>(&self) -> Vec<T> {
        decode(
            &self.submitted,
            T::NAME,
            kxed_task::testing::decode_input::<T>,
        )
    }

    pub(super) fn emitted<E: Event + DeserializeOwned>(&self) -> Vec<E> {
        decode(&self.emitted, E::NAME, kxed_event::decode_payload::<E>)
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        kxed_task::testing::record_submissions(None);
        kxed_event::testing::record_emissions(None);
    }
}

fn recorder(entries: &Entries) -> kxed_event::testing::EmissionRecorder {
    let entries = entries.clone();
    Arc::new(move |name: &'static str, payload: &Bytes| {
        lock(&entries).push((name, payload.clone()));
    })
}

fn submission_recorder(entries: &Entries) -> kxed_task::testing::SubmissionRecorder {
    let entries = entries.clone();
    Arc::new(move |submitted: &kxed_task::testing::Submitted| {
        lock(&entries).push((submitted.name, submitted.input.clone()));
    })
}

fn decode<T>(entries: &Entries, name: &str, parse: impl Fn(&[u8]) -> Option<T>) -> Vec<T> {
    lock(entries)
        .iter()
        .filter(|(recorded, _)| *recorded == name)
        .map(|(_, payload)| {
            parse(&payload[..]).unwrap_or_else(|| panic!("a recorded {name} does not decode"))
        })
        .collect()
}

fn lock(entries: &Entries) -> std::sync::MutexGuard<'_, Vec<(&'static str, Bytes)>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}
