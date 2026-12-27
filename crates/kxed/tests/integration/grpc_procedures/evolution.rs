use super::{call, client, push_varint};
use bytes::Bytes;
use kxed::plugins::rpc::grpc::GrpcProceduresPlugin;
use kxed::prelude::*;
use std::sync::{Arc, Mutex};

#[derive(
    Debug, Clone, PartialEq, Eq, Serialize, Deserialize, garde::Validate, utoipa::ToSchema,
)]
pub struct EvoCard {
    #[garde(skip)]
    pub alias: Option<String>,
    #[garde(skip)]
    pub city: Option<String>,
    #[garde(skip)]
    pub title: Option<String>,
    #[garde(skip)]
    pub zone: Option<String>,
}

#[derive(Clone, Default)]
struct SavedCards(Arc<Mutex<Vec<EvoCard>>>);

#[mutation(name = "grpc_it.card_save", public)]
async fn card_save(ctx: &AppCtx, input: EvoCard) -> Result<String, AppErr> {
    if let Some(saved) = ctx.state::<SavedCards>() {
        saved.0.lock().unwrap().push(input);
    }
    Ok("saved".to_owned())
}

#[query(name = "grpc_it.card_read", public)]
async fn card_read(_ctx: &AppCtx) -> Result<EvoCard, AppErr> {
    Ok(EvoCard {
        alias: Some("DXB".to_owned()),
        city: Some("Dubai".to_owned()),
        title: Some("Editor".to_owned()),
        zone: Some("AE".to_owned()),
    })
}

fn base_loader() -> kxed::config::ConfigLoader {
    let mut loader = kxed::config::ConfigLoader::new();
    for (k, v) in [
        ("fabric.cluster.bind", "127.0.0.1:0"),
        ("fabric.gossip.bind", "127.0.0.1:0"),
        ("server.http.bind", "127.0.0.1:0"),
        ("tasks.storage.url", "sqlite::memory:"),
        ("server.http.h2.enabled", "true"),
        ("server.http.h2.h2c", "true"),
    ] {
        loader = loader.with_override(k, v).expect("override");
    }
    loader
}

fn encode_string_field(buf: &mut Vec<u8>, tag: u64, value: &str) {
    push_varint(buf, (tag << 3) | 2);
    push_varint(buf, value.len() as u64);
    buf.extend_from_slice(value.as_bytes());
}

fn decode_string_fields(mut bytes: &[u8]) -> Vec<(u64, String)> {
    let mut out = Vec::new();
    while !bytes.is_empty() {
        let key = read_varint(&mut bytes);
        let tag = key >> 3;
        let wire = key & 0x07;
        assert_eq!(wire, 2, "expected length-delimited field for tag {tag}");
        let len = read_varint(&mut bytes) as usize;
        let text = String::from_utf8(bytes[..len].to_vec()).expect("utf8");
        bytes = &bytes[len..];
        out.push((tag, text));
    }
    out
}

fn read_varint(bytes: &mut &[u8]) -> u64 {
    let (mut value, mut shift) = (0u64, 0u32);
    loop {
        let byte = bytes[0];
        *bytes = &bytes[1..];
        value |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return value;
        }
        shift += 7;
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn missing_baseline_is_rejected_before_start_with_zero_writes() {
    let saved = SavedCards::default();
    let err = App::new()
        .config(base_loader())
        .provide(saved.clone())
        .plugin(GrpcProceduresPlugin::new())
        .start()
        .await
        .err()
        .expect("missing baseline must fail");
    let msg = err.to_string();
    assert!(msg.contains("with_field_numbers_json"), "{msg}");
    assert!(msg.contains("with_ephemeral_field_numbers"), "{msg}");
    assert!(saved.0.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn incompatible_baseline_is_rejected_before_start_with_zero_writes() {
    let saved = SavedCards::default();
    let bad_baseline = serde_json::json!({
        "version": 1,
        "messages": {
            "EvoCard": {
                "fields": {
                    "city": { "number": 1, "type": "int64" },
                    "title": { "number": 2, "type": "string" }
                }
            }
        }
    })
    .to_string();
    let err = App::new()
        .config(base_loader())
        .provide(saved.clone())
        .plugin(GrpcProceduresPlugin::new().with_field_numbers_json(bad_baseline))
        .start()
        .await
        .err()
        .expect("incompatible baseline must fail");
    assert!(err.to_string().contains("EvoCard.city"), "{err}");
    assert!(saved.0.lock().unwrap().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
async fn committed_baseline_preserves_old_numbers_and_reserves_deleted_numbers() {
    let old_baseline = serde_json::json!({
        "version": 1,
        "messages": {
            "EvoCard": {
                "fields": {
                    "city": { "number": 1, "type": "string" },
                    "title": { "number": 2, "type": "string" },
                    "legacy": { "number": 8, "type": "string" }
                },
                "reserved": [9]
            }
        }
    })
    .to_string();

    let exported_json =
        GrpcProceduresPlugin::export_field_numbers_json(Some(&old_baseline)).expect("export");
    let exported: serde_json::Value = serde_json::from_str(&exported_json).unwrap();
    let card = &exported["messages"]["EvoCard"];
    assert_eq!(card["fields"]["city"]["number"], 1);
    assert_eq!(card["fields"]["title"]["number"], 2);
    assert_eq!(card["fields"]["alias"]["number"], 10);
    assert_eq!(card["fields"]["zone"]["number"], 11);
    assert_eq!(card["reserved"], serde_json::json!([8, 9]));

    let saved = SavedCards::default();
    let running = App::new()
        .config(base_loader())
        .provide(saved.clone())
        .plugin(GrpcProceduresPlugin::new().with_field_numbers_json(old_baseline))
        .start()
        .await
        .expect("start with baseline");
    let mut g = client(&running).await;

    // 旧版线缆字节：仅带 tag 1 (city) 与 tag 2 (title)，验证新版处理器准确落值且 alias/zone 为 None。
    let mut old_wire = Vec::new();
    encode_string_field(&mut old_wire, 1, "Dubai");
    encode_string_field(&mut old_wire, 2, "Editor");
    let resp = call(
        &mut g,
        "/kxed.rpc.Kxed/GrpcItCardSave",
        Bytes::from(old_wire),
        &[],
    )
    .await
    .expect("old wire save");
    assert_eq!(super::value_str(&resp), "saved");
    let records = saved.0.lock().unwrap().clone();
    assert_eq!(
        records,
        vec![EvoCard {
            alias: None,
            city: Some("Dubai".to_owned()),
            title: Some("Editor".to_owned()),
            zone: None,
        }]
    );

    // 反向：新版响应帧中 tag 1 与 tag 2 仍为 city/title，新增的 alias/zone 落在 tag 10/11。
    let read_wire = call(&mut g, "/kxed.rpc.Kxed/GrpcItCardRead", Bytes::new(), &[])
        .await
        .expect("new wire read");
    let fields = decode_string_fields(&read_wire);
    assert_eq!(
        fields,
        vec![
            (1, "Dubai".to_owned()),
            (2, "Editor".to_owned()),
            (10, "DXB".to_owned()),
            (11, "AE".to_owned()),
        ]
    );
}
