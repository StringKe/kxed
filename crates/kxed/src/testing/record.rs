use kxed_event::{Bytes, Event};
use kxed_task::testing::Submitted;
use kxed_task::TaskSpec;
use serde::de::DeserializeOwned;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

type Entries<E> = Arc<Mutex<Vec<E>>>;

/// 本进程准入成功的 Task 提交与已发布的 Event，按发生顺序保存编码后的字节；Drop 时卸下记录器。
pub(super) struct Record {
    submitted: Entries<Submitted>,
    emitted: Entries<(&'static str, Bytes)>,
}

impl Record {
    pub(super) fn install() -> Self {
        let submitted = Entries::default();
        let emitted = Entries::default();
        kxed_task::testing::record_submissions(Some(submission_recorder(&submitted)));
        kxed_event::testing::record_emissions(Some(recorder(&emitted)));
        Self { submitted, emitted }
    }

    pub(super) fn submissions(&self) -> Vec<Submitted> {
        lock(&self.submitted).clone()
    }

    pub(super) fn submitted<T: TaskSpec>(&self) -> Vec<T> {
        lock(&self.submitted)
            .iter()
            .filter(|submitted| submitted.name == T::NAME)
            .map(|submitted| decoded(T::NAME, submitted.decode::<T>()))
            .collect()
    }

    pub(super) fn emitted<E: Event + DeserializeOwned>(&self) -> Vec<E> {
        lock(&self.emitted)
            .iter()
            .filter(|(name, _)| *name == E::NAME)
            .map(|(_, payload)| decoded(E::NAME, kxed_event::decode_payload::<E>(&payload[..])))
            .collect()
    }
}

impl Drop for Record {
    fn drop(&mut self) {
        kxed_task::testing::record_submissions(None);
        kxed_event::testing::record_emissions(None);
    }
}

fn recorder(entries: &Entries<(&'static str, Bytes)>) -> kxed_event::testing::EmissionRecorder {
    let entries = entries.clone();
    Arc::new(move |name: &'static str, payload: &Bytes| {
        lock(&entries).push((name, payload.clone()));
    })
}

fn submission_recorder(entries: &Entries<Submitted>) -> kxed_task::testing::SubmissionRecorder {
    let entries = entries.clone();
    Arc::new(move |submitted: &Submitted| {
        lock(&entries).push(submitted.clone());
    })
}

pub(super) fn decoded<T>(name: &str, value: Option<T>) -> T {
    value.unwrap_or_else(|| panic!("a recorded {name} does not decode"))
}

fn lock<E>(entries: &Mutex<Vec<E>>) -> MutexGuard<'_, Vec<E>> {
    entries.lock().unwrap_or_else(PoisonError::into_inner)
}
