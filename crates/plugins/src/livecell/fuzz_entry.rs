//! `fuzz/` 的入口：对端节点经 mesh 发来的转发 header、应答与载荷走生产解码路径，违反不变式时 panic。
//! 入口返回输入是否解码成功，种子测试据此确认 target 有合法样本。

use crate::livecell::forward::{
    effect_from_value, effect_to_value, LcHeader, LcMessage, LcNotificationAction, LcNotify, LcOp,
    LcRelayBody, LcRender, LcReply, LcUploadAuth, LcUploadCommit, LcUploadRelease,
};
use crate::livecell::mesh::MAX_MESH_HEADER;
use serde::de::DeserializeOwned;
use serde::Serialize;

fn json<T: Serialize + DeserializeOwned>(bytes: &[u8]) -> Option<T> {
    let value: T = serde_json::from_slice(bytes).ok()?;
    let first = serde_json::to_vec(&value).expect("a decoded payload re-encodes");
    let again: T = serde_json::from_slice(&first).expect("re-encoded payload decodes");
    assert_eq!(serde_json::to_vec(&again).ok(), Some(first));
    Some(again)
}

fn header(bytes: &[u8]) -> bool {
    let op = LcHeader::op_of_undecodable(bytes);
    let Ok(header) = LcHeader::decode(bytes) else {
        return false;
    };
    assert_eq!(op, Some(header.op));
    let encoded = header.encode().expect("a decoded header re-encodes");
    assert!(encoded.len() <= MAX_MESH_HEADER);
    let again = LcHeader::decode(&encoded).expect("re-encoded header decodes");
    assert_eq!(again.viewer(), header.viewer());
    true
}

fn reply(bytes: &[u8]) -> bool {
    let Ok(reply) = LcReply::decode(bytes) else {
        return false;
    };
    let encoded = reply.encode().expect("a decoded reply re-encodes");
    LcReply::decode(&encoded).expect("re-encoded reply decodes");
    true
}

/// relay 载荷的 effect 按 kind 标签重建，重建结果再编码必须是不动点。
fn relay(bytes: &[u8]) -> bool {
    let Some(body) = json::<LcRelayBody>(bytes) else {
        return false;
    };
    if let LcRelayBody::Inline(relay) = body {
        if let Ok(effect) = effect_from_value(relay.delivery.effect) {
            let value = effect_to_value(&effect).expect("a rebuilt effect encodes");
            let again = effect_from_value(value.clone()).expect("an effect value rebuilds");
            assert_eq!(effect_to_value(&again).ok(), Some(value));
        }
    }
    true
}

/// 首字节选类型：转发 header、owner 应答、relay 载荷与各 inbound 载荷。
pub fn forward(data: &[u8]) -> bool {
    let Some((selector, bytes)) = data.split_first() else {
        return false;
    };
    match selector % 9 {
        0 => header(bytes),
        1 => reply(bytes),
        2 => relay(bytes),
        3 => json::<LcMessage>(bytes).is_some(),
        4 => json::<LcRender>(bytes).is_some(),
        5 => json::<LcNotify>(bytes).is_some(),
        6 => json::<LcNotificationAction>(bytes).is_some(),
        7 => json::<LcUploadAuth>(bytes).is_some(),
        _ => json::<LcUploadCommit>(bytes).is_some() | json::<LcUploadRelease>(bytes).is_some(),
    }
}

const UPLOAD_HEADERS: [&str; 8] = [
    "content-length",
    "x-kxed-page",
    "x-kxed-connection",
    "x-kxed-csrf",
    "x-kxed-revision",
    "x-kxed-upload-field",
    "x-kxed-upload-name",
    "x-kxed-upload-type",
];

/// 浏览器上传请求头：每行首字节选 header，其余是值。申报长度只接受去掉空白后的十进制整数；
/// 解出的凭据必填项非空，元数据按百分号编码写回再解析得到同一份凭据。
pub fn upload_headers(data: &[u8]) -> bool {
    use crate::livecell::http::upload::headers::{declared_length, upload_credentials};
    use axum::http::{HeaderMap, HeaderName, HeaderValue};
    let mut headers = HeaderMap::new();
    for line in data.split(|byte| *byte == b'\n') {
        let Some((kind, value)) = line.split_first() else {
            continue;
        };
        let name =
            HeaderName::from_static(UPLOAD_HEADERS[usize::from(*kind) % UPLOAD_HEADERS.len()]);
        if let Ok(value) = HeaderValue::from_bytes(value) {
            headers.append(name, value);
        }
    }
    if let Some(length) = declared_length(&headers) {
        let text = headers["content-length"]
            .to_str()
            .expect("a parsed length is text");
        assert_eq!(text.trim().parse::<usize>().ok(), Some(length));
    }
    let Ok(credentials) = upload_credentials(&headers) else {
        return false;
    };
    for required in [
        &credentials.page,
        &credentials.connection,
        &credentials.csrf,
    ] {
        assert!(!required.is_empty());
    }
    assert!(!credentials.field.is_empty() && !credentials.name.is_empty());
    let encode = |text: &str| {
        percent_encoding::utf8_percent_encode(text, percent_encoding::NON_ALPHANUMERIC).to_string()
    };
    let mut again = headers.clone();
    for (name, text) in [
        ("x-kxed-upload-field", &credentials.field),
        ("x-kxed-upload-name", &credentials.name),
        ("x-kxed-upload-type", &credentials.content_type),
    ] {
        let value =
            HeaderValue::from_str(&encode(text)).expect("percent-encoded text is a header value");
        again.insert(name, value);
    }
    let decoded = upload_credentials(&again).expect("re-encoded metadata parses");
    assert_eq!(
        (decoded.field, decoded.name, decoded.content_type),
        (
            credentials.field,
            credentials.name,
            credentials.content_type
        )
    );
    true
}

/// Fly 账户表单的 POST 体，经生产 `Form` 提取器解码。
#[cfg(feature = "livecell-fly")]
pub fn account_form(data: &[u8]) -> bool {
    crate::livecell::fly::http::forms::fuzz_decode(data)
}

/// 组成员送来的 morph HTML。被接受的输入里所有结构都已闭合，追加的可执行标记必须仍被拒绝。
pub fn relay_markup(data: &[u8]) -> bool {
    let html = String::from_utf8_lossy(data);
    if crate::livecell::fanout::check_markup(&html).is_err() {
        return false;
    }
    assert!(!html.contains('\0'));
    for tail in ["<script>", "<a onclick=x>", "<!--"] {
        assert!(crate::livecell::fanout::check_markup(&format!("{html}{tail}")).is_err());
    }
    true
}

/// 合法样本，`fuzz/tests/seeds.rs` 校验后写入初始语料。
pub fn seeds() -> Vec<(&'static str, Vec<u8>)> {
    let viewer = kxed_livecell::Viewer::authenticated("alice")
        .with_tenant("alpha")
        .with_guard("admin")
        .with_auth_session("session");
    let header = LcHeader::from_viewer([1; 8], LcOp::Connect, &viewer);
    let samples: [(u8, Vec<u8>); 9] = [
        (0, header.encode().expect("seed header").to_vec()),
        (
            0,
            LcHeader::from_viewer([1; 8], LcOp::Relay, &viewer)
                .encode()
                .expect("relay seed header")
                .to_vec(),
        ),
        (
            1,
            br#"{"Stream":{"http_status":200,"session":"s","stream":7,"chunks":2,"bytes":9}}"#
                .to_vec(),
        ),
        (
            2,
            br#"{"inline":{"target":{"topic":"orders"},"delivery":{"effect":{"kind":"morph","target":"main","html":"<p>x</p>"},"assets":[]},"seq":3}}"#.to_vec(),
        ),
        (
            2,
            br#"{"inline":{"target":{"topic":"room"},"delivery":{"effect":{"kind":"stream_insert","name":"messages","key":"m1","html":"<li>hi</li>","at":"start","limit":50},"assets":[]},"seq":4}}"#.to_vec(),
        ),
        (
            2,
            br#"{"inline":{"target":{"topic":"room"},"delivery":{"effect":{"kind":"append","target":"log","html":"<li>token</li>"},"assets":[]},"seq":5}}"#.to_vec(),
        ),
        (
            2,
            br#"{"publish":{"topic":"orders:alpha","name":"order.shipped","payload":{"id":7}}}"#
                .to_vec(),
        ),
        (
            2,
            br#"{"notify":{"guard":"user","subject":"alice","level":"success","message":"Export ready"}}"#
                .to_vec(),
        ),
        (
            5,
            br#"{"guard":"user","subject":"alice","level":"info","message":"saved"}"#.to_vec(),
        ),
    ];
    let mut seeds: Vec<_> = samples
        .into_iter()
        .map(|(selector, mut bytes)| {
            bytes.insert(0, selector);
            ("livecell_forward_wire", bytes)
        })
        .collect();
    let upload = [
        "\u{0} 1024 ",
        "\u{1}0123456789abcdef0123456789abcdef",
        "\u{2}connection",
        "\u{3}csrf",
        "\u{4}7",
        "\u{5}attachment",
        "\u{6}Q3%20report%E4%B8%AD.pdf",
        "\u{7}application%2Fpdf",
    ]
    .join("\n");
    seeds.push(("livecell_upload_headers", upload.into_bytes()));
    seeds.push((
        "livecell_relay_markup",
        br#"<div class="row" x-on:click="open = true"><a href="/orders?page=2">Next</a><style>.row{color:red}</style></div>"#.to_vec(),
    ));
    #[cfg(feature = "livecell-fly")]
    seeds.push((
        "fly_account_form",
        b"csrf=token&username=alice&password=secret%21".to_vec(),
    ));
    seeds
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_seeds_cover_full_and_partial_header_decoding() {
        for (_, bytes) in seeds()
            .into_iter()
            .filter(|(target, _)| *target == "livecell_forward_wire")
        {
            assert!(forward(&bytes));
        }
        let bytes = LcHeader::from_viewer([1; 8], LcOp::Relay, &kxed_livecell::Viewer::anonymous())
            .encode()
            .unwrap();
        let mut value: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        value["version"] = 0.into();
        let bytes = serde_json::to_vec(&value).unwrap();
        assert_eq!(LcHeader::op_of_undecodable(&bytes), Some(LcOp::Relay));
        assert!(!header(&bytes));
        assert!(!header(b"not-json"));
        assert!(!header(&vec![b'x'; MAX_MESH_HEADER + 1]));
    }
}
