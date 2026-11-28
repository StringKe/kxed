//! mesh 帧的 plugin 侧形状：出入站都是「路由头 + 净荷」两段，容量在构造时 fail-closed，超限帧不交给传输层退化成无解释失败。

use super::{OwnerId, MAX_MESH_HEADER, MAX_MESH_PAYLOAD};
use bytes::Bytes;

/// 一帧入站投递：`source` 为 `None` 表示没有可信来源，owner 侧按查无此连接处置，不登记 attachment。
#[derive(Clone, Debug)]
pub struct MeshInbound {
    source: Option<OwnerId>,
    header: Bytes,
    payload: Bytes,
}

impl MeshInbound {
    pub fn new(source: Option<OwnerId>, header: Bytes, payload: Bytes) -> Self {
        Self {
            source,
            header,
            payload,
        }
    }

    pub fn source(&self) -> Option<OwnerId> {
        self.source
    }

    pub fn header(&self) -> &Bytes {
        &self.header
    }

    pub fn payload(&self) -> &Bytes {
        &self.payload
    }
}

/// ask 的应答帧。owner 侧产出，接入进程解出头与 body 之后原样透传给浏览器。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MeshReply {
    header: Bytes,
    payload: Bytes,
}

impl MeshReply {
    /// 构造即校验：应答超帧在 owner 侧转成明确的 `TooLarge`，不在传输层截断或静默丢弃。
    pub fn new(header: Bytes, payload: Bytes) -> Result<Self, MeshHandlerError> {
        if header.len() > MAX_MESH_HEADER || payload.len() > MAX_MESH_PAYLOAD {
            return Err(MeshHandlerError::TooLarge);
        }
        Ok(Self { header, payload })
    }

    pub fn header(&self) -> &Bytes {
        &self.header
    }

    pub fn payload(&self) -> &Bytes {
        &self.payload
    }

    pub fn into_parts(self) -> (Bytes, Bytes) {
        (self.header, self.payload)
    }
}

/// owner 侧 ask handler 的失败：`Handler` 携带已脱敏的文案由接入进程原样透传给浏览器，`TooLarge` 表示应答超过帧上限。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MeshHandlerError {
    Handler(Bytes),
    TooLarge,
}

impl From<Bytes> for MeshHandlerError {
    fn from(value: Bytes) -> Self {
        Self::Handler(value)
    }
}

/// 一次 ask 的失败分类：按接入进程需要区分的处置拆分，每种对应独立的 metric outcome 与重试判断。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MeshAskError {
    /// 对端限流、过载或 handler 报错。三者在接入侧是同一件事：这次转发没成，可重试。
    Busy,
    /// 预算耗尽。帧已经交给传输层，对端可能已经执行。
    Timeout,
    /// 发送前就没有可用连接：请求从未离开本机，重发是安全的。
    PeerDead,
    /// 本机或对端已停止收发：请求从未到达 handler。
    Closed,
    /// 目标不可路由：没有通往这个进程的投递路径。
    NoRoute,
    /// 请求或应答超过帧上限。
    TooLarge,
    /// 帧已交给传输层，但连接在应答到达前断开：不能当作未送达重发。
    Interrupted,
}
