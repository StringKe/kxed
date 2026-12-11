/// 回程帧携带的 page 与 revision 是接入节点合成 Remount 信号时的回显来源：navigate 换页由 owner 在代理内部完成，接入节点只能从回程帧学习当前值。
#[derive(serde::Deserialize)]
struct ReplyProbe {
    page: String,
    revision: u64,
}

#[derive(serde::Deserialize)]
struct FrameProbe {
    #[serde(default)]
    event_id: String,
    #[serde(default)]
    kind: String,
}

pub(super) fn frame_event_id(bytes: &[u8]) -> Option<String> {
    serde_json::from_slice::<FrameProbe>(bytes)
        .ok()
        .map(|probe| probe.event_id)
        .filter(|event_id| !event_id.is_empty())
}

pub(super) fn is_connect_frame(bytes: &[u8]) -> bool {
    serde_json::from_slice::<FrameProbe>(bytes)
        .ok()
        .is_some_and(|probe| probe.kind == "connect")
}

pub(super) fn reply_probe(body: &[u8]) -> Option<(String, u64)> {
    serde_json::from_slice::<ReplyProbe>(body)
        .ok()
        .map(|probe| (probe.page, probe.revision))
}
