//! `fuzz/` 的入口：通知通道里的 message 可能是产品写进纯文本的用户输入，也可能是持 PSK 的成员转发来的富通知。

use super::payload::{decode, encode, parse, NotificationPayload};
use super::{reseal_peer_html, strip_unsealed_html, Notification};
use crate::Html;

fn is_class_token(value: &str) -> bool {
    !value.is_empty()
        && value
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'))
}

fn without_html(payload: &NotificationPayload) -> NotificationPayload {
    NotificationPayload {
        icon: None,
        actions: Vec::new(),
        ..payload.clone()
    }
}

/// 纯文本整串当标题；结构化载荷的 color 与 class 只剩合法 token，重编码与剥离未封印片段都不改变解码结果。
/// 接收方重新封印时，`admit` 拒掉的片段不会出现在结果里，被放行的片段带上本进程封印。
pub fn notification_payload(data: &[u8]) -> bool {
    let Ok(message) = std::str::from_utf8(data) else {
        return false;
    };
    let payload = decode(message);
    let structured = parse(message).is_some();
    if !structured {
        let plain = NotificationPayload {
            title: message.to_string(),
            ..NotificationPayload::default()
        };
        assert_eq!(payload, plain);
    }
    assert!(payload.color.as_deref().is_none_or(is_class_token));
    assert!(payload.classes.iter().all(|class| is_class_token(class)));
    assert_eq!(decode(&encode(&payload)), payload);
    assert_eq!(decode(&strip_unsealed_html(message)), payload);
    let (all, refused) = reseal_peer_html(message, |_| true);
    assert_eq!(refused, 0);
    let all = decode(&all);
    assert_eq!(without_html(&all), without_html(&payload));
    let inert = |fragment: &str| !fragment.contains('<');
    let (filtered, _) = reseal_peer_html(message, inert);
    let filtered = decode(&filtered);
    assert_eq!(without_html(&filtered), without_html(&payload));
    assert!(filtered.icon.as_deref().is_none_or(inert));
    assert!(filtered.actions.iter().all(|action| inert(action)));
    assert!(filtered
        .actions
        .iter()
        .all(|action| all.actions.contains(action)));
    structured
}

/// 一条带本进程封印的富通知、一条伪造标记键与图标的载荷和一条纯文本。封印密钥按进程随机生成，
/// 写进语料后在 fuzz 进程里等同于未封印载荷。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let sealed = Notification::success("Saved")
        .body("Order 42 was saved")
        .icon(Html::dangerously_from_raw(
            "<svg viewBox='0 0 24 24'></svg>",
        ))
        .action_html(Html::dangerously_from_raw(
            "<button type=\"button\">Undo</button>",
        ))
        .extra_class("pinned")
        .persistent()
        .message();
    let forged = r#"{"kxed_notification":1,"title":"Hi","icon":"<img src=x onerror=alert(1)>","actions":["<a href=\"javascript:1\">x</a>"],"classes":["a b","ok"],"seal":"00"}"#;
    [
        sealed.as_str(),
        forged,
        "plain text {\"kxed_notification\":1}",
    ]
    .into_iter()
    .map(|message| ("sdui_notification_payload", message.as_bytes().to_vec()))
    .collect()
}
