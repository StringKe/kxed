use kxed::prelude::*;
use std::sync::Mutex;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TaskItem {
    pub id: u64,
    pub title: String,
    pub done: bool,
    pub author: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SessionInfo {
    pub authenticated: bool,
    pub username: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BoardSnapshot {
    pub session: SessionInfo,
    pub tasks: Vec<TaskItem>,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct EmptyInput {}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct CreateTaskInput {
    #[garde(length(chars, min = 1, max = 120))]
    pub title: String,
}

#[derive(Debug, Serialize, Deserialize, Validate, ToSchema)]
pub struct ToggleTaskInput {
    #[garde(range(min = 1))]
    pub id: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct BoardEvent {
    pub kind: String,
    pub actor: String,
    pub task: TaskItem,
}

struct Inner {
    next_id: u64,
    tasks: Vec<TaskItem>,
}

pub struct BoardState {
    inner: Mutex<Inner>,
    events: broadcast::Sender<BoardEvent>,
}

impl BoardState {
    pub fn seeded() -> Self {
        let (events, _) = broadcast::channel(64);
        Self {
            inner: Mutex::new(Inner {
                next_id: 3,
                tasks: vec![
                    TaskItem {
                        id: 1,
                        title: "Verify same-origin /_rpc proxy in Vite dev".to_owned(),
                        done: true,
                        author: "system".to_owned(),
                    },
                    TaskItem {
                        id: 2,
                        title: "Sign in with Cookie session and create a live task".to_owned(),
                        done: false,
                        author: "system".to_owned(),
                    },
                ],
            }),
            events,
        }
    }

    pub fn list(&self) -> Vec<TaskItem> {
        self.inner
            .lock()
            .expect("board state lock")
            .tasks
            .clone()
    }

    pub fn create(&self, title: String, author: String) -> TaskItem {
        let task = {
            let mut guard = self.inner.lock().expect("board state lock");
            let id = guard.next_id;
            guard.next_id += 1;
            let item = TaskItem {
                id,
                title,
                done: false,
                author: author.clone(),
            };
            guard.tasks.push(item.clone());
            item
        };
        let _ = self.events.send(BoardEvent {
            kind: "created".to_owned(),
            actor: author,
            task: task.clone(),
        });
        task
    }

    pub fn toggle(&self, id: u64, actor: String) -> Result<TaskItem, AppErr> {
        let task = {
            let mut guard = self.inner.lock().expect("board state lock");
            let Some(item) = guard.tasks.iter_mut().find(|item| item.id == id) else {
                return Err(
                    AppErr::new(StatusCode::NOT_FOUND, "task not found").with_code("task_not_found")
                );
            };
            item.done = !item.done;
            item.clone()
        };
        let _ = self.events.send(BoardEvent {
            kind: "toggled".to_owned(),
            actor,
            task: task.clone(),
        });
        Ok(task)
    }

    pub fn subscribe(&self) -> broadcast::Receiver<BoardEvent> {
        self.events.subscribe()
    }
}
