//! Redis Streams 协议编解码、RESP2/RESP3 解析与插件 Redis 前置配置校验测试。

use async_trait::async_trait;
use kxed_core::testing::PluginHarness;
use kxed_core::AppCtx;
use kxed_plugins::batch_ingest::{
    is_busygroup_error, parse_xautoclaim_value, parse_xreadgroup_value, stream_key_for_pipeline,
    BatchFlushError, BatchIngestBackendKind, BatchIngestPlugin, BatchPipelineOptions,
    BatchPipelineSpec, BatchRecordCodec, BatchSink, JsonRecordCodec, RedisStreamEnvelope,
};
use kxed_plugins::redis::fred::types::{Key, Map, Value as RedisValue};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct EventDoc {
    id: u64,
    kind: String,
}

struct NoopSink;

#[async_trait]
impl BatchSink<EventDoc> for NoopSink {
    async fn flush(&self, _ctx: &AppCtx, _batch: Vec<EventDoc>) -> Result<(), BatchFlushError> {
        Ok(())
    }
}

#[test]
fn stream_envelope_and_json_codec_round_trip_cleanly() {
    let codec = JsonRecordCodec::<EventDoc>::default();
    let event = EventDoc {
        id: 42,
        kind: "pageview".to_owned(),
    };
    let payload = codec.encode(&event).unwrap();
    let env = RedisStreamEnvelope {
        payload,
        estimated_bytes: 64,
    };
    let map: BTreeMap<String, String> = env.to_fields().into_iter().collect();
    let parsed = RedisStreamEnvelope::from_fields(&map).unwrap();
    assert_eq!(parsed.estimated_bytes, 64);
    assert_eq!(codec.decode(&parsed.payload).unwrap(), event);

    let mut bad_ver = map.clone();
    bad_ver.insert("v".to_owned(), "99".to_owned());
    assert!(RedisStreamEnvelope::from_fields(&bad_ver).is_err());

    let mut no_payload = map;
    no_payload.remove("payload");
    assert!(RedisStreamEnvelope::from_fields(&no_payload).is_err());

    assert!(is_busygroup_error(
        "BUSYGROUP Consumer Group name already exists"
    ));
    assert!(!is_busygroup_error("NOGROUP No such key"));
    assert_eq!(
        stream_key_for_pipeline("kxed:batch_ingest:", "events"),
        "kxed:batch_ingest:events"
    );
}

#[test]
fn xreadgroup_parser_handles_null_resp2_and_resp3_replies() {
    assert!(parse_xreadgroup_value(RedisValue::Null).unwrap().is_empty());

    let resp2 = RedisValue::Array(vec![RedisValue::Array(vec![
        RedisValue::String("kxed:batch_ingest:events".into()),
        RedisValue::Array(vec![RedisValue::Array(vec![
            RedisValue::String("1700000000000-0".into()),
            RedisValue::Array(vec![
                RedisValue::String("v".into()),
                RedisValue::String("1".into()),
                RedisValue::String("payload".into()),
                RedisValue::String(r#"{"id":7,"kind":"click"}"#.into()),
                RedisValue::String("bytes".into()),
                RedisValue::String("32".into()),
            ]),
        ])]),
    ])]);
    let parsed_v2 = parse_xreadgroup_value(resp2).unwrap();
    assert_eq!(parsed_v2.len(), 1);
    assert_eq!(parsed_v2[0].id, "1700000000000-0");
    assert_eq!(
        parsed_v2[0].fields.get("payload").map(String::as_str),
        Some(r#"{"id":7,"kind":"click"}"#)
    );

    let mut field_map: HashMap<Key, RedisValue> = HashMap::new();
    field_map.insert(Key::from("v"), RedisValue::String("1".into()));
    field_map.insert(
        Key::from("payload"),
        RedisValue::String(r#"{"id":8,"kind":"open"}"#.into()),
    );
    let mut stream_map: HashMap<Key, RedisValue> = HashMap::new();
    stream_map.insert(
        Key::from("kxed:batch_ingest:events"),
        RedisValue::Array(vec![RedisValue::Array(vec![
            RedisValue::String("1700000000001-0".into()),
            RedisValue::Map(Map::try_from(field_map).unwrap()),
        ])]),
    );
    let parsed_v3 =
        parse_xreadgroup_value(RedisValue::Map(Map::try_from(stream_map).unwrap())).unwrap();
    assert_eq!(parsed_v3.len(), 1);
    assert_eq!(parsed_v3[0].id, "1700000000001-0");
}

#[test]
fn xautoclaim_parser_supports_redis_6_and_redis_7_with_deleted_ids() {
    let v6 = RedisValue::Array(vec![
        RedisValue::String("0-0".into()),
        RedisValue::Array(vec![RedisValue::Array(vec![
            RedisValue::String("100-0".into()),
            RedisValue::Array(vec![
                RedisValue::String("v".into()),
                RedisValue::String("1".into()),
                RedisValue::String("payload".into()),
                RedisValue::String("{}".into()),
            ]),
        ])]),
    ]);
    let reply6 = parse_xautoclaim_value(v6).unwrap();
    assert_eq!(reply6.next_cursor, "0-0");
    assert_eq!(reply6.entries.len(), 1);
    assert!(reply6.deleted_ids.is_empty());

    let v7 = RedisValue::Array(vec![
        RedisValue::String("200-0".into()),
        RedisValue::Array(vec![
            RedisValue::Array(vec![RedisValue::String("150-0".into()), RedisValue::Null]),
            RedisValue::Array(vec![
                RedisValue::String("151-0".into()),
                RedisValue::Array(vec![
                    RedisValue::String("v".into()),
                    RedisValue::String("1".into()),
                    RedisValue::String("payload".into()),
                    RedisValue::String(r#"{"id":1,"kind":"ok"}"#.into()),
                ]),
            ]),
        ]),
        RedisValue::Array(vec![RedisValue::String("149-0".into())]),
    ]);
    let reply7 = parse_xautoclaim_value(v7).unwrap();
    assert_eq!(reply7.next_cursor, "200-0");
    assert_eq!(reply7.entries.len(), 1);
    assert_eq!(reply7.entries[0].id, "151-0");
    assert_eq!(
        reply7.deleted_ids,
        vec!["149-0".to_owned(), "150-0".to_owned()]
    );
}

#[tokio::test]
async fn redis_backend_without_redis_plugin_or_codec_fails_config_check() {
    let err = PluginHarness::new()
        .config_override("batch_ingest.backend", "redis")
        .plugin(BatchIngestPlugin::new().with_durable_pipeline("events", NoopSink))
        .boot()
        .await
        .err()
        .unwrap();
    assert!(err.to_string().contains("RedisPlugin"), "{err}");

    let spec = BatchPipelineSpec::new("events", NoopSink)
        .with_options(BatchPipelineOptions::new().with_backend(BatchIngestBackendKind::Redis));
    let no_codec = PluginHarness::new()
        .plugin(BatchIngestPlugin::new().with_pipeline_spec(spec))
        .boot()
        .await
        .err()
        .unwrap();
    assert!(
        no_codec.to_string().contains("RedisPlugin") || no_codec.to_string().contains("codec"),
        "{no_codec}"
    );
}
