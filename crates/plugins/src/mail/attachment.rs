use crate::mail::address::validate_header_text;
use crate::mail::MailError;
use bytes::Bytes;
use lettre::message::header::ContentType;
use lettre::message::{Attachment, SinglePart};

#[cfg(feature = "object-store")]
use crate::object_store::{AppCtxObjectStore, ObjectPath, ObjectStoreClient, ObjectStoreError};
#[cfg(feature = "object-store")]
use kxed_core::AppCtx;

const MAX_FILENAME_BYTES: usize = 255;

/// 邮件附件内容载体：直接内存字节，或在开启 `object-store` 特性时从对象存储有界流式拉取。
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum MailAttachmentData {
    /// 已在内存中的字节内容。
    Bytes(Bytes),
    /// 对象存储引用；发送时按分块流式读取并实时校验附件总大小上限，避免将大文件塞进 Outbox JSON。
    #[cfg(feature = "object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    ObjectStore {
        /// 具名存储 disk（`object_store.disks.<disk>`）；为 `None` 时使用缺省对象存储。
        disk: Option<String>,
        /// 对象键路径。
        key: String,
    },
}

/// 邮件附件声明，包含展示文件名、MIME 类型、可选内联 Content-ID 与内容载体。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MailAttachment {
    filename: String,
    content_type: String,
    inline_content_id: Option<String>,
    data: MailAttachmentData,
}

impl MailAttachment {
    /// 构造内存字节附件。
    pub fn bytes(
        filename: impl Into<String>,
        content_type: impl Into<String>,
        data: impl Into<Bytes>,
    ) -> Self {
        Self {
            filename: filename.into(),
            content_type: content_type.into(),
            inline_content_id: None,
            data: MailAttachmentData::Bytes(data.into()),
        }
    }

    /// 构造指向对象存储的延迟流式附件；发送时按分块拉取并实时受 `mail.max_attachment_bytes` 约束。
    #[cfg(feature = "object-store")]
    #[cfg_attr(docsrs, doc(cfg(feature = "object-store")))]
    pub fn from_object_store(
        disk: Option<String>,
        key: impl Into<String>,
        filename: impl Into<String>,
        content_type: impl Into<String>,
    ) -> Self {
        Self {
            filename: filename.into(),
            content_type: content_type.into(),
            inline_content_id: None,
            data: MailAttachmentData::ObjectStore {
                disk,
                key: key.into(),
            },
        }
    }

    /// 标记为内联资源附件，供 HTML 正文通过 `<img src="cid:...">` 引用。
    #[must_use]
    pub fn inline_cid(mut self, content_id: impl Into<String>) -> Self {
        self.inline_content_id = Some(content_id.into());
        self
    }

    pub fn filename(&self) -> &str {
        &self.filename
    }

    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    pub fn inline_content_id(&self) -> Option<&str> {
        self.inline_content_id.as_deref()
    }

    pub fn data(&self) -> &MailAttachmentData {
        &self.data
    }

    /// 校验附件元信息（文件名、MIME 类型、内联 CID 与对象键）防止路径穿越与 Header 注入。
    pub fn validate(&self) -> Result<(), MailError> {
        validate_filename(&self.filename)?;
        validate_content_type(&self.content_type)?;
        if let Some(cid) = &self.inline_content_id {
            validate_inline_cid(cid)?;
        }
        #[cfg(feature = "object-store")]
        if let MailAttachmentData::ObjectStore { disk, key } = &self.data {
            validate_header_text("attachment key", key)?;
            if key.trim().is_empty() {
                return Err(MailError::invalid_request(
                    "object-store attachment key must not be empty",
                ));
            }
            if let Some(disk) = disk {
                validate_header_text("attachment disk", disk)?;
                if disk.trim().is_empty() {
                    return Err(MailError::invalid_request(
                        "object-store attachment disk must not be empty",
                    ));
                }
            }
        }
        Ok(())
    }

    pub(crate) fn memory_len(&self) -> usize {
        match &self.data {
            MailAttachmentData::Bytes(bytes) => bytes.len(),
            #[cfg(feature = "object-store")]
            MailAttachmentData::ObjectStore { .. } => 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedAttachment {
    pub(crate) filename: String,
    pub(crate) content_type: String,
    pub(crate) inline_content_id: Option<String>,
    pub(crate) bytes: Bytes,
}

impl ResolvedAttachment {
    pub(crate) fn to_single_part(&self) -> Result<SinglePart, MailError> {
        let content_type = ContentType::parse(&self.content_type).map_err(|_| {
            MailError::invalid_request(format!(
                "invalid attachment content_type {:?}",
                self.content_type
            ))
        })?;
        let builder = match &self.inline_content_id {
            Some(cid) => Attachment::new_inline_with_name(cid.clone(), self.filename.clone()),
            None => Attachment::new(self.filename.clone()),
        };
        Ok(builder.body(self.bytes.to_vec(), content_type))
    }
}

/// 校验并解析全部附件（内存字节直接计入，对象存储附件流式拉取），累计体积不超过 `max_attachment_bytes`。
pub(crate) async fn resolve_attachments(
    attachments: &[MailAttachment],
    max_attachment_bytes: usize,
    #[cfg(feature = "object-store")] state: Option<&kxed_core::plugin::AppState>,
) -> Result<(Vec<ResolvedAttachment>, usize), MailError> {
    let mut resolved = Vec::with_capacity(attachments.len());
    let mut total_bytes = 0usize;
    for item in attachments {
        item.validate()?;
        let bytes = match &item.data {
            MailAttachmentData::Bytes(data) => {
                total_bytes =
                    add_checked_attachment_bytes(total_bytes, data.len(), max_attachment_bytes)?;
                data.clone()
            }
            #[cfg(feature = "object-store")]
            MailAttachmentData::ObjectStore { disk, key } => {
                let remaining = max_attachment_bytes.saturating_sub(total_bytes);
                let data = fetch_from_object_store(
                    state,
                    disk.as_deref(),
                    key,
                    remaining,
                    max_attachment_bytes,
                )
                .await?;
                total_bytes =
                    add_checked_attachment_bytes(total_bytes, data.len(), max_attachment_bytes)?;
                data
            }
        };
        resolved.push(ResolvedAttachment {
            filename: item.filename.clone(),
            content_type: item.content_type.clone(),
            inline_content_id: item.inline_content_id.clone(),
            bytes,
        });
    }
    Ok((resolved, total_bytes))
}

fn add_checked_attachment_bytes(
    current: usize,
    added: usize,
    limit: usize,
) -> Result<usize, MailError> {
    let next = current.saturating_add(added);
    if next > limit {
        return Err(MailError::invalid_request(format!(
            "total attachment size exceeds mail.max_attachment_bytes ({limit} bytes)"
        )));
    }
    Ok(next)
}

#[cfg(feature = "object-store")]
async fn fetch_from_object_store(
    state: Option<&kxed_core::plugin::AppState>,
    disk: Option<&str>,
    key: &str,
    remaining_budget: usize,
    total_limit: usize,
) -> Result<Bytes, MailError> {
    let store = resolve_store_client(state, disk)?;
    let path = ObjectPath::from(key);
    let mut reader = store
        .reader(&path)
        .await
        .map_err(|error| map_object_store_error(key, error))?;
    if reader.meta().size > remaining_budget as u64 {
        return Err(MailError::invalid_request(format!(
            "object-store attachment {key:?} ({} bytes) exceeds mail.max_attachment_bytes ({total_limit} bytes)",
            reader.meta().size
        )));
    }
    let capacity = usize::try_from(reader.meta().size)
        .unwrap_or(0)
        .min(remaining_budget);
    let mut buffer = Vec::with_capacity(capacity);
    while let Some(chunk) = reader
        .next_chunk()
        .await
        .map_err(|error| map_object_store_error(key, error))?
    {
        if buffer.len().saturating_add(chunk.len()) > remaining_budget {
            return Err(MailError::invalid_request(format!(
                "object-store attachment {key:?} exceeds mail.max_attachment_bytes ({total_limit} bytes)"
            )));
        }
        buffer.extend_from_slice(&chunk);
    }
    Ok(Bytes::from(buffer))
}

#[cfg(feature = "object-store")]
fn resolve_store_client(
    state: Option<&kxed_core::plugin::AppState>,
    disk: Option<&str>,
) -> Result<std::sync::Arc<ObjectStoreClient>, MailError> {
    let Some(state) = state else {
        return Err(MailError::AttachmentFailed {
            reason: "object-store attachment requires Mailer obtained from AppCtx with ObjectStorePlugin registered".to_owned(),
        });
    };
    let ctx = AppCtx::new(state.clone());
    let result = match disk {
        Some(name) => ctx.object_store_of(name),
        None => ctx.object_store(),
    };
    result.map_err(|error| MailError::AttachmentFailed {
        reason: error.to_string(),
    })
}

#[cfg(feature = "object-store")]
fn map_object_store_error(key: &str, error: ObjectStoreError) -> MailError {
    if error.is_not_found() {
        MailError::AttachmentNotFound {
            key: key.to_owned(),
        }
    } else if error.is_unavailable() {
        MailError::AttachmentUnavailable {
            reason: error.to_string(),
        }
    } else {
        MailError::AttachmentFailed {
            reason: error.to_string(),
        }
    }
}

fn validate_filename(filename: &str) -> Result<(), MailError> {
    validate_header_text("attachment filename", filename)?;
    let trimmed = filename.trim();
    if trimmed.is_empty() || trimmed.len() > MAX_FILENAME_BYTES {
        return Err(MailError::invalid_request(
            "attachment filename must be 1..=255 bytes",
        ));
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('"') {
        return Err(MailError::invalid_request(
            "attachment filename must not contain path separators or double quotes",
        ));
    }
    Ok(())
}

fn validate_content_type(content_type: &str) -> Result<(), MailError> {
    validate_header_text("attachment content_type", content_type)?;
    if content_type.trim().is_empty() || ContentType::parse(content_type).is_err() {
        return Err(MailError::invalid_request(
            "attachment content_type must be a valid MIME type",
        ));
    }
    Ok(())
}

fn validate_inline_cid(cid: &str) -> Result<(), MailError> {
    validate_header_text("attachment inline_cid", cid)?;
    if cid.is_empty()
        || cid.len() > 200
        || cid.chars().any(char::is_whitespace)
        || cid.contains('<')
        || cid.contains('>')
    {
        return Err(MailError::invalid_request(
            "attachment inline_cid must be 1..=200 non-whitespace characters without angle brackets",
        ));
    }
    Ok(())
}
