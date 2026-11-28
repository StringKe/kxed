use crate::task::TaskId;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Default)]
pub(super) struct Readers(Mutex<HashMap<TaskId, Entry>>);

struct Entry {
    changed: watch::Sender<()>,
    subscribers: usize,
}

pub(crate) struct Reader {
    registry: Arc<Readers>,
    id: TaskId,
    changed: watch::Receiver<()>,
}

impl Readers {
    pub(super) fn subscribe(self: &Arc<Self>, id: TaskId) -> Reader {
        let mut readers = self.0.lock().unwrap_or_else(|error| error.into_inner());
        let entry = readers.entry(id).or_insert_with(|| Entry {
            changed: watch::channel(()).0,
            subscribers: 0,
        });
        entry.subscribers += 1;
        Reader {
            registry: self.clone(),
            id,
            changed: entry.changed.subscribe(),
        }
    }

    pub(super) fn notify(&self, id: TaskId) {
        let readers = self.0.lock().unwrap_or_else(|error| error.into_inner());
        if let Some(entry) = readers.get(&id) {
            // 完成提示只唤醒该任务的读者，重复提示合并为一次重新读取。
            entry.changed.send_replace(());
        }
    }
}

impl Reader {
    pub(crate) async fn changed(&mut self) {
        self.changed
            .changed()
            .await
            .expect("a registered reader retains its notification sender");
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut readers = self
            .registry
            .0
            .lock()
            .unwrap_or_else(|error| error.into_inner());
        let entry = readers.get_mut(&self.id).expect("reader is registered");
        entry.subscribers -= 1;
        if entry.subscribers == 0 {
            readers.remove(&self.id);
        }
    }
}
