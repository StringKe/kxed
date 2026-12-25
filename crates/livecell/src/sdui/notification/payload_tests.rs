use super::{Notification, NotificationTheme, reseal_peer_html, strip_unsealed_html};
use crate::NotificationRecord;
use crate::sdui::PreEscaped;
use crate::sdui::actions::Button;
use serde_json::Value;

const ICON: &str = "<svg viewBox='0 0 24 24'></svg>";
const FOREIGN_SEAL: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn render(message: String) -> String {
    let record = NotificationRecord {
        id: "a1b2c3d4".to_string(),
        level: "info".to_string(),
        message,
        read: false,
    };
    NotificationTheme::new().render_to_string(&[record])
}

fn rich() -> String {
    Notification::success("Saved")
        .body("Order 42")
        .icon(PreEscaped(ICON))
        .action_html(Button::make("Undo").render_to_string())
        .persistent()
        .message()
}

/// 另一个进程编出的载荷：结构相同，封印是本进程算不出的值。
fn from_another_process(message: &str) -> String {
    let mut value: Value = serde_json::from_str(message).expect("rich payload is JSON");
    value["seal"] = Value::from(FOREIGN_SEAL);
    value.to_string()
}

#[test]
fn the_seal_is_a_256_bit_tag_bound_to_icon_and_actions() {
    let genuine: Value = serde_json::from_str(&rich()).expect("rich payload is JSON");
    let tag = genuine["seal"]
        .as_str()
        .expect("seal is a string")
        .to_string();
    assert_eq!(tag.len(), 64, "{tag}");
    assert!(tag.bytes().all(|byte| byte.is_ascii_hexdigit()), "{tag}");

    let mut swapped = genuine.clone();
    swapped["actions"][0] = Value::from("<img src=x onerror=alert(1)>");
    let html = render(swapped.to_string());
    assert!(!html.contains("onerror"), "{html}");
    assert!(!html.contains(ICON), "{html}");

    let mut moved = genuine.clone();
    moved["icon"] = genuine["actions"][0].clone();
    moved["actions"] = Value::Array(vec![Value::from(ICON)]);
    let html = render(moved.to_string());
    assert!(!html.contains(ICON), "{html}");
    assert!(!html.contains(">Undo</button>"), "{html}");

    let mut truncated = genuine;
    truncated["seal"] = Value::from(&tag[..32]);
    let html = render(truncated.to_string());
    assert!(!html.contains(ICON), "{html}");
}

fn admit_all(_: &str) -> bool {
    true
}

/// 纯文本通知常把用户输入原样回显。内容本身写成富载荷的样子也只能得到转义过的文字，动作与图标这类原样输出的 HTML 只认本进程 `Notification` 编出来的载荷。
#[test]
fn a_plain_message_shaped_like_a_rich_payload_never_emits_trusted_html() {
    let forged = |seal: &str| {
        format!(
            "{{\"kxed_notification\":1,\"title\":\"Saved\",\"icon\":\"<svg onload=alert(1)>\",\"actions\":[\"<img src=x onerror=alert(1)>\"]{seal}}}"
        )
    };
    for seal in ["".to_string(), format!(",\"seal\":\"{FOREIGN_SEAL}\"")] {
        let seal = seal.as_str();
        let html = render(forged(seal));
        assert!(!html.contains("<img"), "{html}");
        assert!(!html.contains("<svg onload"), "{html}");
        assert!(!html.contains("kxed-notification-icon"), "{html}");
        assert!(!html.contains("kxed-notification-actions"), "{html}");
        assert!(html.contains("<!--kx:t-->Saved<!--/kx:t--></p>"), "{html}");
    }
    let genuine = render(rich());
    assert!(genuine.contains(ICON));
    assert!(genuine.contains("<!--kx:t-->Undo<!--/kx:t--></button>"));
}

#[test]
fn a_rich_notification_keeps_icon_and_actions_across_processes() {
    let wire = from_another_process(&strip_unsealed_html(&rich()));
    let unsealed = render(wire.clone());
    assert!(!unsealed.contains(ICON), "{unsealed}");
    assert!(!unsealed.contains("Undo</button>"), "{unsealed}");
    assert!(
        !unsealed.contains("<!--kx:t-->Undo<!--/kx:t--></button>"),
        "{unsealed}"
    );

    let (resealed, refused) = reseal_peer_html(&wire, admit_all);
    assert_eq!(refused, 0);
    let html = render(resealed);
    assert!(html.contains(ICON), "{html}");
    assert!(
        html.contains("<!--kx:t-->Undo<!--/kx:t--></button>"),
        "{html}"
    );
    assert!(
        html.contains("<!--kx:t-->Order 42<!--/kx:t--></p>"),
        "{html}"
    );
    assert!(html.contains("kxed-color-success"), "{html}");
    assert!(
        !html.contains("x-data="),
        "persistent survives the round trip: {html}"
    );
}

#[test]
fn the_sender_strips_html_it_cannot_vouch_for() {
    let forged = "{\"kxed_notification\":1,\"title\":\"Saved\",\"icon\":\"<svg></svg>\",\"actions\":[\"<button>x</button>\"]}";
    let stripped = strip_unsealed_html(forged);
    let (resealed, refused) = reseal_peer_html(&stripped, admit_all);
    assert_eq!(refused, 0);
    let html = render(resealed);
    assert!(!html.contains("<svg></svg>"), "{html}");
    assert!(!html.contains("kxed-notification-icon"), "{html}");
    assert!(!html.contains("kxed-notification-actions"), "{html}");
    assert!(html.contains("<!--kx:t-->Saved<!--/kx:t--></p>"), "{html}");
}

#[test]
fn the_receiver_drops_fragments_its_check_refuses() {
    let hostile = Notification::make("Saved")
        .icon(PreEscaped("<img src=x onerror=alert(1)>"))
        .action_html(Button::make("Undo").render_to_string())
        .message();
    let wire = from_another_process(&strip_unsealed_html(&hostile));
    let (resealed, refused) = reseal_peer_html(&wire, |fragment| !fragment.contains("onerror"));
    assert_eq!(refused, 1);
    let html = render(resealed);
    assert!(!html.contains("onerror"), "{html}");
    assert!(
        html.contains("<!--kx:t-->Undo<!--/kx:t--></button>"),
        "{html}"
    );
}

#[test]
fn a_plain_message_passes_both_directions_unchanged() {
    for message in ["Deploy queued", "{\"title\":\"not a payload\"}"] {
        assert_eq!(strip_unsealed_html(message), message);
        assert_eq!(
            reseal_peer_html(message, admit_all),
            (message.to_string(), 0)
        );
    }
}
