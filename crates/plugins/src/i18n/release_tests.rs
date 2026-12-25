use super::release::{
    MessageRelease, MessageReleaseError, MessageTarget, publish_messages, restore_messages,
};
use crate::delivery::{
    DeliveryError, DeliveryHandle, DeliverySigningKey, MemoryDeliveryStore, sha256_hex,
    verify_ed25519_signature,
};
use serde_json::Value;
use std::sync::Arc;

fn delivery(key: Option<DeliverySigningKey>) -> DeliveryHandle {
    DeliveryHandle::new(Arc::new(MemoryDeliveryStore::new()), key, "/_delivery")
}

fn signed_delivery() -> DeliveryHandle {
    delivery(Some(DeliverySigningKey::from_seed(&[7; 32]).unwrap()))
}

fn release(build: u64, sources: &[(&str, &str)]) -> MessageRelease {
    MessageRelease {
        build,
        min_client_build: 0,
        max_client_build: None,
        baseline: Some("title = Title\ncart = { $count } items\n".to_owned()),
        sources: sources
            .iter()
            .map(|(tag, ftl)| ((*tag).to_owned(), (*ftl).to_owned()))
            .collect(),
    }
}

/// 按客户端的信任链读取当前文案：验签名、验索引摘要、验语言文件摘要。
async fn read_as_client(delivery: &DeliveryHandle, target: &MessageTarget) -> (Value, Vec<String>) {
    let signed = delivery
        .build_signed_pack_manifest(&target.app_id, &target.channel, &target.pack_id)
        .await
        .unwrap()
        .unwrap();
    verify_ed25519_signature(
        &delivery.public_key_base64().unwrap(),
        &signed.json_bytes,
        &signed.signature_base64.unwrap(),
    )
    .unwrap();
    let load = |file: String| async move {
        delivery
            .get_pack_asset_with_sha256(&target.app_id, &target.channel, &target.pack_id, &file)
            .await
            .unwrap()
            .unwrap()
            .0
    };
    let index_bytes = load(signed.manifest.url.replace("assets/", "")).await;
    assert_eq!(sha256_hex(&index_bytes), signed.manifest.sha256);
    let index: Value = serde_json::from_slice(&index_bytes).unwrap();
    assert_eq!(index["build"], signed.manifest.build);
    let mut texts = Vec::new();
    for (tag, file) in index["locales"].as_object().unwrap() {
        let bytes = load(file["file"].as_str().unwrap().to_owned()).await;
        assert_eq!(sha256_hex(&bytes), file["sha256"].as_str().unwrap());
        assert_eq!(file["size"], bytes.len());
        texts.push(format!("{tag}: {}", std::str::from_utf8(&bytes).unwrap()));
    }
    (index, texts)
}

#[tokio::test]
async fn published_messages_verify_from_the_signature_down_to_each_language() {
    let delivery = signed_delivery();
    let target = MessageTarget::new("shop", "stable");
    let mut first = release(
        1,
        &[
            ("en", "title = New"),
            ("zh-cn", "title = 新标题"),
            ("en", "cart = { $count } things"),
        ],
    );
    first.min_client_build = 5;
    first.max_client_build = Some(10);
    publish_messages(&delivery, &target, first).await.unwrap();

    let (index, texts) = read_as_client(&delivery, &target).await;
    assert_eq!(
        (
            &index["format"],
            &index["minClientBuild"],
            &index["maxClientBuild"]
        ),
        (&1.into(), &5.into(), &10.into())
    );
    assert_eq!(
        texts,
        [
            "en: title = New\ncart = { $count } things",
            "zh-CN: title = 新标题"
        ]
    );
}

#[tokio::test]
async fn restoring_an_old_build_serves_its_content_under_a_higher_build() {
    let delivery = signed_delivery();
    let target = MessageTarget::new("shop", "stable").with_pack_id("game-text");
    for (build, ftl) in [(1, "title = First"), (2, "title = Broken")] {
        publish_messages(&delivery, &target, release(build, &[("en", ftl)]))
            .await
            .unwrap();
    }
    restore_messages(&delivery, &target, 1, 3).await.unwrap();
    let (index, texts) = read_as_client(&delivery, &target).await;
    assert_eq!(index["build"], 3);
    assert_eq!(texts, ["en: title = First"]);

    assert!(matches!(
        restore_messages(&delivery, &target, 1, 3).await,
        Err(MessageReleaseError::Delivery(
            DeliveryError::RollbackRejected { latest: 3, .. }
        ))
    ));
    assert!(matches!(
        restore_messages(&delivery, &target, 9, 10).await,
        Err(MessageReleaseError::BuildNotFound(9))
    ));
}

#[tokio::test]
async fn a_rejected_release_leaves_the_current_messages_in_place() {
    let delivery = signed_delivery();
    let target = MessageTarget::new("shop", "stable");
    publish_messages(&delivery, &target, release(1, &[("en", "title = Good")]))
        .await
        .unwrap();

    let rejected = [
        release(2, &[("en", "title = Good\ncart = { $cuont } items")]),
        release(2, &[("en", "title = { $n")]),
        release(2, &[("not a tag", "title = Good")]),
        release(1, &[("en", "title = Same build")]),
        MessageRelease {
            min_client_build: 9,
            max_client_build: Some(8),
            ..release(2, &[("en", "title = Range")])
        },
    ];
    for item in rejected {
        assert!(publish_messages(&delivery, &target, item).await.is_err());
    }
    let (_, texts) = read_as_client(&delivery, &target).await;
    assert_eq!(texts, ["en: title = Good"]);
}

#[tokio::test]
async fn publishing_without_a_signing_key_is_refused() {
    let result = publish_messages(
        &delivery(None),
        &MessageTarget::new("shop", "stable"),
        release(1, &[("en", "title = New")]),
    )
    .await;
    assert!(matches!(result, Err(MessageReleaseError::Invalid(_))));
}

/// 样例取自真实 HTTP 响应，`@kxed/fluent` 的测试读同一份；索引或文件格式变化时两边一起失败。
#[tokio::test]
async fn published_files_match_the_contract_shared_with_the_client() {
    let contract: Value = serde_json::from_str(include_str!("release_contract.json")).unwrap();
    let sources: Vec<(&str, &str)> = contract["sources"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(tag, ftl)| (tag.as_str(), ftl.as_str().unwrap()))
        .collect();
    let delivery = signed_delivery();
    let target = MessageTarget::new("shop", "stable");
    let mut release = release(contract["build"].as_u64().unwrap(), &sources);
    release.baseline = None;
    release.min_client_build = contract["minClientBuild"].as_u64().unwrap();
    release.max_client_build = contract["maxClientBuild"].as_u64();
    publish_messages(&delivery, &target, release).await.unwrap();

    let files = contract["files"].as_object().unwrap();
    for (path, body) in files.iter().filter(|(path, _)| path.starts_with("assets/")) {
        let (bytes, _) = delivery
            .get_pack_asset_with_sha256(
                &target.app_id,
                &target.channel,
                &target.pack_id,
                path.trim_start_matches("assets/"),
            )
            .await
            .unwrap()
            .unwrap();
        assert_eq!(std::str::from_utf8(&bytes).unwrap(), body.as_str().unwrap());
    }

    let signed = delivery
        .build_signed_pack_manifest(&target.app_id, &target.channel, &target.pack_id)
        .await
        .unwrap()
        .unwrap();
    let mut published: Value = serde_json::from_slice(&signed.json_bytes).unwrap();
    let recorded: Value = serde_json::from_str(files["pack.json"].as_str().unwrap()).unwrap();
    published["publishedAt"] = recorded["publishedAt"].clone();
    assert_eq!(published, recorded);
}
