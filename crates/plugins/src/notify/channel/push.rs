use super::Outcome;
use crate::notify::store::outbox::Delivery;
use kxed_core::plugin::AppState;
use kxed_core::push_spi::{InstalledUserPush, UserNotice};
use kxed_core::{PushError, Reject, Uid};

/// 裸 subject 在多 guard 应用里会推到别的 guard 的同名在线连接，无 guard 前缀的 `user` 记录不推送，记入死信等规整后重放。
const BARE_USER_RECIPIENT: &str = "the user recipient was written before recipients carried a guard; migrate recipient_kind/recipient_id to `identity` (`<guard>:<subject>`) and then run `notify dead retry`";

/// 在线推送是尽力而为的提示，站内信才是事实来源：离线不补发；`Unconfirmed` 的帧可能已经到达，重发会让用户看到两条提示，所以同样按已处理结算。
pub(super) async fn deliver(push: &InstalledUserPush, state: &AppState, row: &Delivery) -> Outcome {
    if row.recipient.is_bare_user() {
        return Outcome::Dead(BARE_USER_RECIPIENT.to_owned());
    }
    if !row.recipient.is_user() {
        return Outcome::Dead("the push channel only reaches user recipients".to_owned());
    }
    let Ok(body) = serde_json::from_str::<serde_json::Value>(&row.body) else {
        return Outcome::Dead("stored push body is not JSON".to_owned());
    };
    let notice = UserNotice {
        id: row.notification_id.clone(),
        name: row.name.clone(),
        body,
    };
    let uid = Uid::from(row.recipient.id().to_owned());
    match push.push(state, uid, notice).await {
        Ok(true) => Outcome::Done("delivered"),
        Ok(false) | Err(PushError::Rejected(Reject::NoRoute)) => Outcome::Done("offline"),
        Err(PushError::Unconfirmed) => Outcome::Done("unconfirmed"),
        // 本进程的投递面没有运行（启动早期、停机中或命令进程）：换一个时刻或进程再投。
        Err(PushError::Rejected(Reject::Closed)) => {
            Outcome::Unavailable(Reject::Closed.to_string())
        }
        Err(PushError::Rejected(reject @ (Reject::TooLarge | Reject::Encode))) => {
            Outcome::Dead(reject.to_string())
        }
        Err(error) => Outcome::Retry(error.to_string()),
    }
}
