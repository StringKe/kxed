use super::{InstalledUserPush, UserNotice, UserPush, UserPushFuture};
use crate::plugin::AppState;
use crate::{PushError, Reject, Uid};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Recording {
    seen: Mutex<Vec<(Uid, UserNotice)>>,
}

impl UserPush for Recording {
    fn push(&self, state: &AppState, uid: Uid, notice: UserNotice) -> UserPushFuture {
        // 实现按调用方的 state 判定投递面：这里用是否带 `Online` 标记代表 runtime 在运行。
        let online = state.contains::<Online>();
        self.seen.lock().unwrap().push((uid, notice));
        Box::pin(async move {
            if online {
                Ok(true)
            } else {
                Err(PushError::Rejected(Reject::Closed))
            }
        })
    }
}

struct Online;

fn notice() -> UserNotice {
    UserNotice {
        id: "n1".to_owned(),
        name: "invoice_paid".to_owned(),
        body: serde_json::json!({ "invoice": 7 }),
    }
}

#[tokio::test]
async fn the_installed_push_forwards_the_notice_and_the_callers_state() {
    let recording = Arc::new(Recording::default());
    let installed = InstalledUserPush::new(recording.clone());

    let stopped = installed.push(&AppState::default(), Uid::from("u1"), notice());
    assert_eq!(stopped.await, Err(PushError::Rejected(Reject::Closed)));

    let running = AppState::with_framework_state(Online).unwrap();
    let delivered = installed.clone().push(&running, Uid::from("u2"), notice());
    assert_eq!(delivered.await, Ok(true));

    let seen = recording.seen.lock().unwrap();
    let uids: Vec<&Uid> = seen.iter().map(|(uid, _)| uid).collect();
    assert_eq!(uids, [&Uid::from("u1"), &Uid::from("u2")]);
    assert_eq!(seen[1].1, notice());
}
