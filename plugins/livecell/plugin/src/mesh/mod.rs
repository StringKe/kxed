//! 跨进程 SPI。plugin 用自己的域类型表达对 mesh 的全部要求，host 在 facade 侧
//! 实现 `LivecellMesh` 并注入；签名里不出现任何 Fabric 类型，plugin 因此既不需要
//! 也不允许反向依赖传输实现。

mod frame;
mod local;
#[cfg(test)]
pub(crate) mod scripted;

pub use frame::{MeshAskError, MeshHandlerError, MeshInbound, MeshReply};
pub use local::{InstalledLivecellMesh, LocalLivecellMesh};

use bytes::Bytes;
use kxed_core::Reject;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;
use tokio::sync::watch;

/// 本 plugin 的会话流量在 host wire 上占用的 kind 编号。它表达三条通用属性：
/// 承载它的进程必须能接公开连接；drain 期放行既有会话只拒新建；路由头走独立的
/// metadata 段。host 侧实现必须把自己的编号与它绑在编译期断言上。
pub const MESH_WIRE_KIND: u16 = 29;

/// 单帧净荷上限。转发前按它 fail-closed 给出 413，否则超限的命令体只会在传输层
/// 退化成一次无解释的 503；实现方的单帧上限不得低于它，绑定在 host 侧编译期断言。
pub const MAX_MESH_PAYLOAD: usize = 64 * 1024;

/// 单帧路由头上限。wire 头走独立的 header 段而不是净荷，编码超出它是
/// `HeaderTooLarge`，与净荷超限分开计量与处置。
pub const MAX_MESH_HEADER: usize = 2 * 1024;

/// 归址标签：8 字节唯一指向一个进程的一次 incarnation。plugin 把它编码进 page
/// token 前缀，进程重启换代之后旧标签必然解析不到任何存活进程。
pub type PinnedTag = [u8; 8];

/// 进程标识的不透明句柄。plugin 只做相等、哈希与排序，绝不解释它的构成；
/// 编号的分配、生成与生命周期都属于 host 的成员面。
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Debug)]
pub struct OwnerId(u128);

impl OwnerId {
    /// 只给 `LivecellMesh` 的实现方：host 在自己的节点标识与它之间零成本换算。
    pub const fn new(raw: u128) -> Self {
        Self(raw)
    }

    pub const fn into_raw(self) -> u128 {
        self.0
    }
}

impl fmt::Display for OwnerId {
    /// 日志与告警要能与 host 侧的节点标识直接对照，因此固定成 32 位小写十六进制
    /// 大端表示，而不是 `Debug` 的十进制。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", const_hex::encode(self.0.to_be_bytes()))
    }
}

/// 异步方法的返回形状。装箱是 object safety 的代价：mesh 实现要能按部署形态
/// 在 N=1 与 N>1 之间整体替换，因此必须是 trait object。
pub type MeshAskFuture = Pin<Box<dyn Future<Output = Result<MeshReply, MeshAskError>> + Send>>;

/// plugin 对 mesh 的全部要求。N=1 用 `LocalLivecellMesh`，N>1 由 host 注入真实
/// 实现，两种实现下 plugin 的代码路径完全相同。
pub trait LivecellMesh: Send + Sync {
    fn local_owner(&self) -> OwnerId;

    /// 本机当前 incarnation 的归址标签：铸造 page token 时写进前缀。
    fn local_pinned_tag(&self) -> PinnedTag;

    /// 当前存活的全部进程，含本机。作废广播与 attachment 回收按它判定对端还在，
    /// 调用方自己滤掉本机。
    fn live_owners(&self) -> Vec<OwnerId>;

    /// 存活进程的归址标签表，含本机。整表返回而不是逐个解析：归址的宽限倒计时
    /// 只该被「标签集合本身变了」推迟，逐个查找看不见集合的变化。
    fn live_owner_tags(&self) -> Vec<(PinnedTag, OwnerId)>;

    /// 成员视图版本的订阅端。版本变化表示存活集合可能已变，归址与代理会话据此
    /// 重新判定，而不是按固定周期轮询。
    fn subscribe_membership(&self) -> watch::Receiver<u64>;

    /// 启动配置是否声明了多进程。成立时转发与恢复的 auto 在 start 期立即开启，
    /// 不成立时等 `is_cluster_observed` 在运行期首次成立再开启。
    fn is_cluster_configured(&self) -> bool;

    /// 本机是否确实处在集群里：配置声明过，或运行期观察到过远端进程。配置没声明
    /// 却被别的进程当 seed 时它成立而 `is_cluster_configured` 不成立，守卫据此报错。
    fn is_cluster_observed(&self) -> bool;

    /// 本进程能否承接浏览器的公开连接。归址下任何进程都可能成为 owner，接不了
    /// 公开连接的进程铸造的 token 对全集群永远失效，转发因此按它 fail-closed。
    fn accepts_public_connections(&self) -> bool;

    /// 尽力而为的单向投递：Relay 扇出、keepalive、Detach 与推送回帧都走它。
    /// 失败只表示这一帧没送到，调用方记账后继续，不改变会话状态。
    fn tell(&self, target: OwnerId, header: Bytes, payload: Bytes) -> Result<(), Reject>;

    /// 请求应答式投递：接入进程用它把浏览器命令单跳转发给持有 page 的进程，
    /// `timeout` 是本次调用的完整预算。
    fn ask(
        &self,
        target: OwnerId,
        header: Bytes,
        payload: Bytes,
        timeout: Duration,
    ) -> MeshAskFuture;
}
