//! 通知载荷的编解码。runtime 层的通知通道只带 `level` 与 `message` 两个字符串，富通知因此把标题、正文、图标、动作与时长编成 JSON 塞进 `message`，渲染时再解回来。

use super::duration::NotificationDuration;
use super::position::NotificationPosition;
use serde_json::{Map, Value};
use std::sync::OnceLock;

/// 载荷标记键与版本。产品直接调用 `EventCtx::notify` 写的纯文本没有这个键，解码时整串当标题渲染，两种来源可以在同一个会话里共存。
const MARKER: &str = "kxed_notification";
const VERSION: u64 = 1;

/// 图标与动作按原样 HTML 输出，只有带本进程封印的载荷才保留它们：纯文本通道里的用户输入可以伪造出标记键，却算不出进程随机密钥下的 BLAKE3 keyed MAC。
/// 跨进程时发送方先剥掉自己验不过的片段，接收方对剩下且通过结构检查的片段重新封印，见 `strip_unsealed_html` 与 `reseal_peer_html`。
const SEAL: &str = "seal";

fn seal(icon: Option<&str>, actions: &[String]) -> blake3::Hash {
    static KEY: OnceLock<[u8; blake3::KEY_LEN]> = OnceLock::new();
    let key = KEY.get_or_init(|| {
        let mut key = [0; blake3::KEY_LEN];
        getrandom::fill(&mut key)
            .expect("OS random source is available for the notification seal key");
        key
    });
    let sealed = serde_json::to_vec(&(icon, actions)).expect("strings serialize to JSON");
    blake3::keyed_hash(key, &sealed)
}

/// `blake3::Hash` 的相等比较是常量时间，标签比较不泄露匹配前缀长度。
fn sealed(object: &Map<String, Value>, icon: Option<&str>, actions: &[String]) -> bool {
    text(object, SEAL)
        .and_then(|tag| blake3::Hash::from_hex(tag).ok())
        .is_some_and(|tag| tag == seal(icon, actions))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct NotificationPayload {
    pub title: String,
    pub body: Option<String>,
    pub icon: Option<String>,
    pub color: Option<String>,
    pub duration: NotificationDuration,
    pub assertive: bool,
    /// 没声明时用 `NotificationTheme` 的默认位置。
    pub position: Option<NotificationPosition>,
    pub actions: Vec<String>,
    pub classes: Vec<String>,
}

pub(super) fn encode(payload: &NotificationPayload) -> String {
    let icon = payload.icon.as_deref().filter(|icon| !icon.is_empty());
    let actions: Vec<String> = payload
        .actions
        .iter()
        .filter(|action| !action.is_empty())
        .cloned()
        .collect();
    let mut object = Map::new();
    object.insert(MARKER.to_string(), Value::from(VERSION));
    object.insert("title".to_string(), Value::from(payload.title.clone()));
    object.insert("duration".to_string(), Value::from(payload.duration.wire()));
    object.insert("assertive".to_string(), Value::from(payload.assertive));
    insert_text(&mut object, "body", payload.body.as_deref());
    insert_text(&mut object, "icon", icon);
    insert_text(&mut object, "color", payload.color.as_deref());
    insert_text(
        &mut object,
        "position",
        payload.position.map(NotificationPosition::token),
    );
    insert_list(&mut object, "actions", &actions);
    insert_list(&mut object, "classes", &payload.classes);
    object.insert(
        SEAL.to_string(),
        Value::from(seal(icon, &actions).to_hex().as_str()),
    );
    Value::Object(object).to_string()
}

pub(super) fn decode(message: &str) -> NotificationPayload {
    let Some(object) = parse(message) else {
        return NotificationPayload {
            title: message.to_string(),
            ..NotificationPayload::default()
        };
    };
    let icon = text(&object, "icon");
    let actions = strings(&object, "actions");
    let trusted = sealed(&object, icon.as_deref(), &actions);
    NotificationPayload {
        title: text(&object, "title").unwrap_or_default(),
        body: text(&object, "body"),
        icon: icon.filter(|_| trusted),
        color: text(&object, "color").filter(|value| is_class_token(value)),
        duration: duration(&object),
        assertive: object
            .get("assertive")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
        position: text(&object, "position")
            .and_then(|token| NotificationPosition::from_token(&token)),
        actions: if trusted { actions } else { Vec::new() },
        classes: strings(&object, "classes")
            .into_iter()
            .filter(|value| is_class_token(value))
            .collect(),
    }
}

/// 转发给 session 所在进程之前调用：本进程验不过封印的图标与动作就地剥掉，接收方因此可以把剩下的片段当作发送方自产的内容。纯文本消息原样返回。
pub fn strip_unsealed_html(message: &str) -> String {
    if parse(message).is_none() {
        return message.to_string();
    }
    encode(&decode(message))
}

/// 接收集群成员转发来的消息时调用：图标与动作逐片段过 `admit`，通过的用本进程密钥重新封印。返回值的第二项是被 `admit` 拒掉的片段数，纯文本消息原样返回。
pub fn reseal_peer_html(message: &str, admit: impl Fn(&str) -> bool) -> (String, usize) {
    let Some(object) = parse(message) else {
        return (message.to_string(), 0);
    };
    let icon = text(&object, "icon");
    let actions = strings(&object, "actions");
    let offered = usize::from(icon.is_some()) + actions.len();
    let mut payload = decode(message);
    payload.icon = icon.filter(|icon| admit(icon.as_str()));
    payload.actions = actions
        .into_iter()
        .filter(|action| admit(action.as_str()))
        .collect();
    let kept = usize::from(payload.icon.is_some()) + payload.actions.len();
    (encode(&payload), offered - kept)
}

/// class 只放行 ASCII 字母、数字、`-` 与 `_`。载荷由服务端自产，收紧字符集是为了让主题作者能按名字预测最终 class 列表，不必担心一条通知带进空格拆出来的额外 class。
fn is_class_token(value: &str) -> bool {
    !value.is_empty()
        && value.chars().all(|character| {
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
        })
}

pub(super) fn parse(message: &str) -> Option<Map<String, Value>> {
    let Value::Object(object) = serde_json::from_str::<Value>(message).ok()? else {
        return None;
    };
    (object.get(MARKER).and_then(Value::as_u64) == Some(VERSION)).then_some(object)
}

fn duration(object: &Map<String, Value>) -> NotificationDuration {
    object.get("duration").and_then(Value::as_u64).map_or_else(
        NotificationDuration::default,
        NotificationDuration::from_wire,
    )
}

fn text(object: &Map<String, Value>, key: &str) -> Option<String> {
    object
        .get(key)
        .and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .map(str::to_string)
}

fn strings(object: &Map<String, Value>, key: &str) -> Vec<String> {
    object
        .get(key)
        .and_then(Value::as_array)
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .filter(|value| !value.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn insert_text(object: &mut Map<String, Value>, key: &str, value: Option<&str>) {
    if let Some(value) = value.filter(|value| !value.is_empty()) {
        object.insert(key.to_string(), Value::from(value));
    }
}

fn insert_list(object: &mut Map<String, Value>, key: &str, values: &[String]) {
    if values.is_empty() {
        return;
    }
    object.insert(
        key.to_string(),
        Value::Array(
            values
                .iter()
                .map(|value| Value::from(value.clone()))
                .collect(),
        ),
    );
}
