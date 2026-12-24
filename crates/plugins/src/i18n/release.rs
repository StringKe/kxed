//! 把 Fluent 文案发布给客户端：每种语言一个按内容命名的 `.ftl`，外加一份索引，经 Delivery 分包签名下发。
//! `@kxed/fluent` 的 `createDeliveryMessages` 读取同一格式。

use crate::delivery::{sha256_hex, DeliveryError, DeliveryHandle, NewPackRelease, PackRelease};
use bytes::Bytes;
use kxed_core::AppErr;
use kxed_i18n::{check_message_sources, I18nError, Locale, MessageSourceIssue};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 默认的文案分包标识，与客户端缺省值一致。
pub const DEFAULT_MESSAGE_PACK_ID: &str = "messages";
const MESSAGE_INDEX_FORMAT: u32 = 1;
const RELEASE_HISTORY_LIMIT: usize = 256;

/// 文案发到哪个应用、渠道与分包。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageTarget {
    pub app_id: String,
    pub channel: String,
    pub pack_id: String,
}

impl MessageTarget {
    pub fn new(app_id: impl Into<String>, channel: impl Into<String>) -> Self {
        Self {
            app_id: app_id.into(),
            channel: channel.into(),
            pack_id: DEFAULT_MESSAGE_PACK_ID.to_owned(),
        }
    }

    #[must_use]
    pub fn with_pack_id(mut self, pack_id: impl Into<String>) -> Self {
        self.pack_id = pack_id.into();
        self
    }
}

/// 一次文案发布。内容整体替换上一次发布的文案，没写进来的键回到客户端自带文案。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MessageRelease {
    /// 必须大于上一次发布的构建号。
    pub build: u64,
    /// 适用的客户端构建号下限（含）。
    pub min_client_build: u64,
    /// 适用的客户端构建号上限（含）。填当前最新客户端的构建号，以后的新版就不会被这份文案盖住；`None` 表示不限。
    pub max_client_build: Option<u64>,
    /// 客户端自带的默认语言 FTL，用来核对键名与变量名；`None` 时只查语法与空值。
    pub baseline: Option<String>,
    /// `(语言标签, FTL)`。
    pub sources: Vec<(String, String)>,
}

#[non_exhaustive]
#[derive(Debug, thiserror::Error)]
pub enum MessageReleaseError {
    #[error(transparent)]
    Source(#[from] I18nError),
    #[error("message release was rejected: {}", join_issues(.0))]
    Issues(Vec<MessageSourceIssue>),
    #[error("message release was rejected: {0}")]
    Invalid(String),
    #[error("message build {0} was not found")]
    BuildNotFound(u64),
    #[error(transparent)]
    Delivery(#[from] DeliveryError),
}

fn join_issues(issues: &[MessageSourceIssue]) -> String {
    issues
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

impl From<MessageReleaseError> for AppErr {
    fn from(error: MessageReleaseError) -> Self {
        match error {
            MessageReleaseError::Delivery(error) => error.into(),
            MessageReleaseError::BuildNotFound(_) => AppErr::not_found(),
            error => AppErr::bad_request(error.to_string()),
        }
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MessageIndex {
    format: u32,
    build: u64,
    min_client_build: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    max_client_build: Option<u64>,
    locales: BTreeMap<String, MessageFile>,
}

#[derive(Debug, Serialize, Deserialize)]
struct MessageFile {
    file: String,
    sha256: String,
    size: usize,
}

/// 检查并发布一版文案。任何一条有问题都整份拒绝，客户端继续用上一版。
pub async fn publish_messages(
    delivery: &DeliveryHandle,
    target: &MessageTarget,
    release: MessageRelease,
) -> Result<PackRelease, MessageReleaseError> {
    let sources = release
        .sources
        .iter()
        .map(|(tag, ftl)| Ok((Locale::parse(tag)?, ftl.as_str())))
        .collect::<Result<Vec<_>, I18nError>>()?;
    let issues = check_message_sources(release.baseline.as_deref(), &sources)?;
    if !issues.is_empty() {
        return Err(MessageReleaseError::Issues(issues));
    }

    let mut merged: BTreeMap<String, String> = BTreeMap::new();
    for (locale, ftl) in sources {
        let text = merged.entry(locale.to_string()).or_default();
        if !text.is_empty() && !text.ends_with('\n') {
            text.push('\n');
        }
        text.push_str(ftl);
    }

    let mut index = MessageIndex {
        format: MESSAGE_INDEX_FORMAT,
        build: release.build,
        min_client_build: release.min_client_build,
        max_client_build: release.max_client_build,
        locales: BTreeMap::new(),
    };
    check_index(delivery, target, &index).await?;
    for (tag, ftl) in merged {
        let sha256 = sha256_hex(ftl.as_bytes());
        // 文件名取自内容，新旧两版互不覆盖，退回旧版时文件仍在。
        let file = format!("{tag}-{}.ftl", &sha256[..16]);
        let size = ftl.len();
        delivery
            .upload_pack_asset(
                &target.app_id,
                &target.channel,
                &target.pack_id,
                &file,
                Bytes::from(ftl),
            )
            .await?;
        index
            .locales
            .insert(tag, MessageFile { file, sha256, size });
    }
    publish_index(delivery, target, &index).await
}

/// 退回 `from_build` 的内容：以更高的 `new_build` 重新发布同一批文件，客户端按正常更新换上。
/// 适用的客户端范围沿用当时的设置。
pub async fn restore_messages(
    delivery: &DeliveryHandle,
    target: &MessageTarget,
    from_build: u64,
    new_build: u64,
) -> Result<PackRelease, MessageReleaseError> {
    let history = delivery
        .store()
        .list_packs(
            &target.app_id,
            &target.channel,
            &target.pack_id,
            RELEASE_HISTORY_LIMIT,
        )
        .await?;
    let source = history
        .into_iter()
        .find(|pack| pack.build == from_build)
        .ok_or(MessageReleaseError::BuildNotFound(from_build))?;
    let (bytes, _) = delivery
        .get_pack_asset_with_sha256(
            &target.app_id,
            &target.channel,
            &target.pack_id,
            &source.file_name,
        )
        .await?
        .ok_or(MessageReleaseError::BuildNotFound(from_build))?;
    let mut index: MessageIndex = serde_json::from_slice(&bytes)
        .map_err(|error| MessageReleaseError::Invalid(format!("stored message index: {error}")))?;
    index.build = new_build;
    check_index(delivery, target, &index).await?;
    publish_index(delivery, target, &index).await
}

async fn check_index(
    delivery: &DeliveryHandle,
    target: &MessageTarget,
    index: &MessageIndex,
) -> Result<(), MessageReleaseError> {
    if delivery.public_key_base64().is_none() {
        return Err(MessageReleaseError::Invalid(
            "delivery has no signing key, clients refuse unsigned messages".to_owned(),
        ));
    }
    if index
        .max_client_build
        .is_some_and(|max| max < index.min_client_build)
    {
        return Err(MessageReleaseError::Invalid(
            "max_client_build is lower than min_client_build".to_owned(),
        ));
    }
    // 先于上传文件核对，构建号写错时不留下无主文件。
    let latest = delivery
        .store()
        .latest_pack(&target.app_id, &target.channel, &target.pack_id)
        .await?;
    match latest {
        Some(latest) if index.build <= latest.build => Err(DeliveryError::RollbackRejected {
            app_id: target.app_id.clone(),
            channel: format!("{}/packs/{}", target.channel, target.pack_id),
            attempted: index.build,
            latest: latest.build,
        }
        .into()),
        _ => Ok(()),
    }
}

async fn publish_index(
    delivery: &DeliveryHandle,
    target: &MessageTarget,
    index: &MessageIndex,
) -> Result<PackRelease, MessageReleaseError> {
    let bytes = serde_json::to_vec(index)
        .map_err(|error| MessageReleaseError::Invalid(format!("message index: {error}")))?;
    let digest = sha256_hex(&bytes);
    let release = delivery
        .publish_pack(NewPackRelease {
            app_id: target.app_id.clone(),
            channel: target.channel.clone(),
            pack_id: target.pack_id.clone(),
            version: index.build.to_string(),
            build: index.build,
            min_shell_build: index.min_client_build,
            file_name: format!("index-{}-{}.json", index.build, &digest[..16]),
            release_key_id: None,
            entry: None,
            permissions: Vec::new(),
            notes: None,
            bytes: Bytes::from(bytes),
        })
        .await?;
    Ok(release)
}
