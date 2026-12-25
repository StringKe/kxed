//! Redis Streams 协议编解码、RESP2/RESP3 解析与插件 Redis 前置配置校验测试。

use async_trait::async_trait;
use kxed_core::AppCtx;
use kxed_core::testing::PluginHarness;
use kxed_plugins::batch_ingest::{
    BatchFlushError, BatchIngestBackendKind, BatchIngestPlugin, BatchPipelineOptions,
    BatchPipelineSpec, BatchRecordCodec, BatchSink, JsonRecordCodec, RedisStreamEnvelope,
    is_busygroup_error, parse_xautoclaim_value, parse_xreadgroup_value, stream_key_for_pipeline,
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
        "kxed:batch_ingest:{pipeline:events}"
    );
    let escaped = stream_key_for_pipeline("kxed:{hijack}:", "pipe}a{b%25");
    assert_eq!(escaped, "kxed:%7Bhijack%7D:{pipeline:pipe%7Da%7Bb%2525}");
    assert_eq!(
        stream_key_for_pipeline("kxed:batch_ingest:", ""),
        "kxed:batch_ingest:{pipeline:}"
    );
    let slots: std::collections::BTreeSet<u16> = (0..64)
        .map(|i| {
            let key = stream_key_for_pipeline("kxed:{team}:", &format!("pipe-{i}"));
            kxed_plugins::redis::fred::util::redis_keyslot(key.as_bytes())
        })
        .collect();
    assert!(
        slots.len() > 16,
        "prefix braces must not pin pipelines to one slot: {slots:?}"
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

#[tokio::test]
#[ignore = "needs KXED_TEST_REDIS_CLUSTER_URL pointing to a Redis Cluster"]
async fn fred_stream_transport_round_trips_and_xacks_atomically_on_cluster() {
    use kxed_plugins::batch_ingest::{
        FredStreamTransport, RedisBatchAddOutcome, RedisStreamTransport,
    };
    use kxed_plugins::redis::fred::prelude::{ClientLike, Config, Pool};
    use std::time::Duration;

    let url = std::env::var("KXED_TEST_REDIS_CLUSTER_URL")
        .expect("set KXED_TEST_REDIS_CLUSTER_URL to a Redis Cluster");
    let config = Config::from_url(&url).expect("valid cluster url");
    let pool = Pool::new(config, None, None, None, 2).expect("build cluster pool");
    let conn = pool.connect();
    pool.wait_for_connect().await.expect("connect cluster");

    let transport = FredStreamTransport::new(pool.clone());
    let prefix = format!("kxed:{{cluster}}:bi:{}:", std::process::id());
    let group = "workers";
    for pipeline in ["events", "metrics", "audit}x{y"] {
        let key = stream_key_for_pipeline(&prefix, pipeline);
        transport.xgroup_create_mkstream(&key, group).await.unwrap();
        transport.xgroup_create_mkstream(&key, group).await.unwrap();

        let entries = vec![
            RedisStreamEnvelope {
                payload: r#"{"id":1,"kind":"a"}"#.to_owned(),
                estimated_bytes: 20,
            }
            .to_fields(),
            RedisStreamEnvelope {
                payload: r#"{"id":2,"kind":"b"}"#.to_owned(),
                estimated_bytes: 20,
            }
            .to_fields(),
        ];
        let added = transport
            .xadd_batch_if_capacity(&key, 2, &entries)
            .await
            .unwrap();
        let ids = match added {
            RedisBatchAddOutcome::Added(ids) => ids,
            other => panic!("expected Added, got {other:?}"),
        };
        assert_eq!(ids.len(), 2);
        assert_eq!(
            transport
                .xadd_batch_if_capacity(&key, 2, &entries[..1])
                .await
                .unwrap(),
            RedisBatchAddOutcome::Full { current_len: 2 }
        );
        assert_eq!(transport.xlen(&key).await.unwrap(), 2);

        let read = transport
            .xreadgroup(&key, group, "c1", 10, None)
            .await
            .unwrap();
        assert_eq!(read.len(), 2);

        let claimed = transport
            .xautoclaim(&key, group, "c2", Duration::from_millis(0), "0-0", 10)
            .await
            .unwrap();
        assert_eq!(claimed.entries.len(), 2);

        let acked = transport.xack(&key, group, &ids).await.unwrap();
        assert_eq!(acked, 2);
        assert_eq!(transport.xlen(&key).await.unwrap(), 0);
    }

    let _ = pool.quit().await;
    conn.abort();
}
