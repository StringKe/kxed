use crate::ResourceError;
use kxed_livecell_sdui::Viewer;
use std::sync::Arc;

/// 已按全应用统一的 actor id 类型转换的 `*_by_id` 列值；0、nil uuid 与空串表示没有登录用户。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuditActorId {
    Int(i64),
    Uuid([u8; 16]),
    Text(Arc<str>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AuditStamp {
    pub actor_type: Arc<str>,
    pub actor_id: AuditActorId,
}

/// Fly 不认识认证实现与 actor id 类型，由宿主把可信 viewer 换算成操作者。
/// 无法换算时返回错误，本次写入随之失败，不能回落为 system 或零值。
pub trait RecordAudit: Send + Sync + 'static {
    fn stamp(&self, viewer: &Viewer) -> Result<AuditStamp, ResourceError>;
}
