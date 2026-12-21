use super::*;
use crate::redis::RedisConfig;
use fred::prelude::ClientLike;
use kxed_core::ConfigLoader;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;

#[test]
fn crc16_matches_xmodem_check_value_and_redis_official_vectors() {
    assert_eq!(crc16_xmodem(b"123456789"), 0x31C3);
    assert_eq!(key_slot("123456789"), 0x31C3 % HASH_SLOT_COUNT);
    assert_eq!(key_slot(""), 0);

    // Redis Cluster 规范文档示例：首个非空 `{...}` 决定槽位
    assert_eq!(
        key_slot("{user1000}.following"),
        key_slot("{user1000}.followers")
    );
    assert_eq!(key_slot("{user1000}.following"), key_slot("user1000"));
    assert_eq!(key_slot("foo{bar}{zap}"), key_slot("bar"));
    assert_eq!(key_slot("foo{{bar}}zap"), key_slot("{bar"));

    // 空 `{}` 被忽略且不会回退查找后面的 `{bar}`，整键参与哈希
    assert_eq!(
        key_slot("foo{}{bar}"),
        crc16_xmodem(b"foo{}{bar}") % HASH_SLOT_COUNT
    );
    assert_eq!(key_slot("{}foo"), crc16_xmodem(b"{}foo") % HASH_SLOT_COUNT);
    assert_eq!(key_slot("{}"), crc16_xmodem(b"{}") % HASH_SLOT_COUNT);
    assert_eq!(
        key_slot("foo{bar"),
        crc16_xmodem(b"foo{bar") % HASH_SLOT_COUNT
    );
    assert_eq!(
        key_slot("foo}bar"),
        crc16_xmodem(b"foo}bar") % HASH_SLOT_COUNT
    );
    assert_eq!(
        key_slot("}foo{bar}"),
        key_slot("bar"),
        "闭合括号出现在首个开括号之前时，首个 `{{...}}` 仍生效"
    );
}

#[test]
fn key_slot_matches_fred_redis_keyslot_across_edge_cases() {
    let samples: &[&[u8]] = &[
        b"",
        b"a",
        b"123456789",
        b"kxed:task:{default}:meta",
        b"{user1000}.following",
        b"foo{}{bar}",
        b"foo{{bar}}zap",
        b"foo{bar}{zap}",
        b"{}foo",
        b"foo{",
        b"foo}",
        b"}a{b}c",
        b"prefix:{%00}:suffix",
        "中文:{租户}:键".as_bytes(),
        &[0x00, b'{', 0xff, 0xfe, b'}', 0x01],
        &[0x80, 0x81, b'{', b'}', b'{', 0x42, b'}'],
    ];
    for sample in samples {
        assert_eq!(
            key_slot_bytes(sample),
            fred::util::redis_keyslot(sample),
            "mismatch for {sample:?}"
        );
    }
}

#[test]
fn escape_and_prefix_helpers_prevent_collision_and_hijacking() {
    assert_eq!(escape_hash_tag("plain:key-1_2"), "plain:key-1_2");
    assert_eq!(escape_hash_tag("a{b}c%d"), "a%7Bb%7Dc%25d");
    assert_ne!(escape_hash_tag("a{b}"), escape_hash_tag("a%7Bb%7D"));
    assert_ne!(escape_hash_tag("%00"), EMPTY_TAG_SENTINEL);

    let prefix = strip_or_escape_prefix("tenant:{hijack}:v1:");
    assert!(!prefix.contains('{') && !prefix.contains('}'));
    assert_eq!(prefix, "tenant:%7Bhijack%7D:v1:");
}

#[test]
fn hash_tag_and_tagged_key_keep_keys_in_same_slot_for_hostile_inputs() {
    assert_eq!(hash_tag(""), "{%00}");
    assert_eq!(hash_tag("alpha"), "{alpha}");
    assert_eq!(hash_tag("a}b{c%d"), "{a%7Db%7Bc%25d}");

    assert_eq!(
        tagged_key("kxed:sm", "order:1", "inst"),
        "kxed:sm:{order:1}:inst"
    );
    assert_eq!(
        tagged_key("kxed:push:", "topic:orders", ":seq"),
        "kxed:push:{topic:orders}:seq"
    );
    assert_eq!(tagged_key("", "slot", "a"), "{slot}:a");
    assert_eq!(tagged_key("kxed", "slot", ""), "kxed:{slot}");
    assert_eq!(tagged_key("", "slot", ""), "{slot}");

    for (prefix, tag) in [
        ("app:{hijack}:v1", "entity:42"),
        ("app:{a}{b}:", "x}y{z%1"),
        ("plain", ""),
        ("", ""),
    ] {
        let k1 = tagged_key(prefix, tag, "inst");
        let k2 = tagged_key(prefix, tag, "{other}:hist");
        let k3 = tagged_key(prefix, tag, "");
        assert!(
            is_same_slot(&[&k1, &k2, &k3]),
            "keys must share one slot: {k1}, {k2}, {k3}"
        );
        assert_eq!(key_slot(&k1), key_slot(&hash_tag(tag)));
    }
}

#[test]
fn is_same_slot_and_group_keys_by_slot_preserve_order_and_duplicates() {
    assert!(is_same_slot::<&str>(&[]));
    assert!(is_same_slot(&["only-one"]));
    assert!(is_same_slot(&["a:{tag}:1", "b:{tag}:2", "{tag}"]));

    let keys = vec![
        "k:{slot_a}:0".to_owned(),
        "k:{slot_b}:1".to_owned(),
        "k:{slot_a}:2".to_owned(),
        "k:{slot_b}:1".to_owned(),
        "k:{slot_c}:4".to_owned(),
    ];
    assert!(!is_same_slot(&keys));

    let groups = group_keys_by_slot(&keys);
    let slot_a = key_slot("slot_a");
    let slot_b = key_slot("slot_b");
    let slot_c = key_slot("slot_c");
    assert_eq!(groups.get(&slot_a), Some(&vec![0, 2]));
    assert_eq!(groups.get(&slot_b), Some(&vec![1, 3]));
    assert_eq!(groups.get(&slot_c), Some(&vec![4]));

    let mut restored = vec![String::new(); keys.len()];
    for indices in groups.values() {
        for &idx in indices {
            restored[idx] = keys[idx].clone();
        }
    }
    assert_eq!(restored, keys);
}

#[tokio::test]
async fn mget_values_and_del_keys_work_on_standalone_mock_server() {
    let store: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::from([
        ("k:a".to_owned(), "va".to_owned()),
        ("k:b".to_owned(), "vb".to_owned()),
    ])));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("redis://{}", listener.local_addr().unwrap());
    let server_store = Arc::clone(&store);
    let server = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let store = Arc::clone(&server_store);
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut reader = BufReader::new(read);
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                        return;
                    }
                    let Some(count) = line
                        .trim_end()
                        .strip_prefix('*')
                        .and_then(|n| n.parse::<usize>().ok())
                    else {
                        return;
                    };
                    let mut parts = Vec::with_capacity(count);
                    for _ in 0..count {
                        line.clear();
                        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
                            return;
                        }
                        let len: usize =
                            line.trim_end().strip_prefix('$').unwrap().parse().unwrap();
                        let mut buf = vec![0u8; len + 2];
                        reader.read_exact(&mut buf).await.unwrap();
                        buf.truncate(len);
                        parts.push(String::from_utf8(buf).unwrap());
                    }
                    let cmd = parts[0].to_ascii_uppercase();
                    let reply = match cmd.as_str() {
                        "PING" => b"+PONG\r\n".to_vec(),
                        "QUIT" => {
                            let _ = write.write_all(b"+OK\r\n").await;
                            return;
                        }
                        "GET" => {
                            let guard = store.lock().unwrap();
                            match guard.get(&parts[1]) {
                                Some(v) => format!("${}\r\n{v}\r\n", v.len()).into_bytes(),
                                None => b"$-1\r\n".to_vec(),
                            }
                        }
                        "MGET" => {
                            let guard = store.lock().unwrap();
                            let mut out = format!("*{}\r\n", parts.len() - 1).into_bytes();
                            for key in &parts[1..] {
                                match guard.get(key) {
                                    Some(v) => out.extend_from_slice(
                                        format!("${}\r\n{v}\r\n", v.len()).as_bytes(),
                                    ),
                                    None => out.extend_from_slice(b"$-1\r\n"),
                                }
                            }
                            out
                        }
                        "DEL" => {
                            let mut guard = store.lock().unwrap();
                            let removed = parts[1..]
                                .iter()
                                .filter(|key| guard.remove(*key).is_some())
                                .count();
                            format!(":{removed}\r\n").into_bytes()
                        }
                        _ => b"+OK\r\n".to_vec(),
                    };
                    if write.write_all(&reply).await.is_err() {
                        return;
                    }
                }
            });
        }
    });

    let config = ConfigLoader::testing()
        .with_override("redis.url", url)
        .unwrap()
        .with_override("redis.pool_size", 1)
        .unwrap()
        .load()
        .unwrap()
        .config::<RedisConfig>()
        .unwrap();
    let pool = config
        .build_pool(config.client_config().await.unwrap())
        .unwrap();
    pool.init().await.unwrap();

    let empty: Vec<Option<String>> = mget_values(&pool, &[] as &[&str]).await.unwrap();
    assert!(empty.is_empty());

    let single: Vec<Option<String>> = mget_values(&pool, &["k:missing"]).await.unwrap();
    assert_eq!(single, vec![None]);

    let batch: Vec<Option<String>> = mget_values(&pool, &["k:b", "k:missing", "k:a", "k:b"])
        .await
        .unwrap();
    assert_eq!(
        batch,
        vec![
            Some("vb".to_owned()),
            None,
            Some("va".to_owned()),
            Some("vb".to_owned())
        ]
    );

    assert_eq!(del_keys(&pool, &[] as &[&str]).await.unwrap(), 0);
    assert_eq!(
        del_keys(&pool, &["k:a", "k:missing", "k:b"]).await.unwrap(),
        2
    );
    assert_eq!(del_keys(&pool, &["k:a"]).await.unwrap(), 0);

    let _ = pool.quit().await;
    server.abort();
}
