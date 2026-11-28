use serde::{Deserialize, Serialize};

/// 集群内节点的唯一稳定标识（从 1 开始，0 为非法值）。
pub type NodeId = u64;

/// 共识任期号（单调递增，0 表示尚未开始选举）。
pub type Term = u64;

/// 复制日志序号（从 1 开始，0 表示空日志哨兵）。
pub type LogIndex = u64;

/// 日志坐标，由 `(term, index)` 唯一确定一条日志条目。
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct LogId {
    pub term: Term,
    pub index: LogIndex,
}

impl LogId {
    pub const ZERO: Self = Self { term: 0, index: 0 };

    pub const fn new(term: Term, index: LogIndex) -> Self {
        Self { term, index }
    }
}

/// 客户端请求幂等标识，用于防止重试或 Leader 切换导致的重复执行。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ClientRequestId {
    pub client_id: u64,
    pub request_seq: u64,
}

impl ClientRequestId {
    pub const fn new(client_id: u64, request_seq: u64) -> Self {
        Self {
            client_id,
            request_seq,
        }
    }
}

/// 持久化日志条目的载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum EntryPayload {
    /// Leader 当选时写入的空操作条目，用于安全提交之前任期的日志。
    Blank,
    /// 业务状态机命令（序列化后的字节流及可选客户端幂等标识）。
    Normal {
        command: Vec<u8>,
        request_id: Option<ClientRequestId>,
    },
}

/// 复制日志中的单条记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LogEntry {
    pub index: LogIndex,
    pub term: Term,
    pub payload: EntryPayload,
}

impl LogEntry {
    pub fn log_id(&self) -> LogId {
        LogId::new(self.term, self.index)
    }

    pub fn blank(index: LogIndex, term: Term) -> Self {
        Self {
            index,
            term,
            payload: EntryPayload::Blank,
        }
    }

    pub fn normal(
        index: LogIndex,
        term: Term,
        command: Vec<u8>,
        request_id: Option<ClientRequestId>,
    ) -> Self {
        Self {
            index,
            term,
            payload: EntryPayload::Normal {
                command,
                request_id,
            },
        }
    }
}

/// 已通过多数派确认提交、待应用到状态机的反序列化命令条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommittedEntry<C> {
    pub index: LogIndex,
    pub term: Term,
    pub command: C,
}

/// 快照元信息，包含覆盖的最大日志坐标与 blake3 完整性校验和。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotMeta {
    pub last_included_index: LogIndex,
    pub last_included_term: Term,
    pub checksum: [u8; 32],
    pub size_bytes: u64,
}

impl SnapshotMeta {
    pub fn log_id(&self) -> LogId {
        LogId::new(self.last_included_term, self.last_included_index)
    }
}

/// 完整快照数据，包含元信息与原始载荷字节。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snapshot {
    pub meta: SnapshotMeta,
    pub data: Vec<u8>,
}

impl Snapshot {
    /// 构造快照并计算 blake3 校验和。
    pub fn build(last_included_index: LogIndex, last_included_term: Term, data: Vec<u8>) -> Self {
        let checksum = *blake3::hash(&data).as_bytes();
        let size_bytes = data.len() as u64;
        Self {
            meta: SnapshotMeta {
                last_included_index,
                last_included_term,
                checksum,
                size_bytes,
            },
            data,
        }
    }

    /// 校验快照载荷与元信息中的 blake3 摘要和长度是否一致。
    pub fn is_valid(&self) -> bool {
        if self.data.len() as u64 != self.meta.size_bytes {
            return false;
        }
        let actual = *blake3::hash(&self.data).as_bytes();
        actual == self.meta.checksum
    }
}

/// 共识节点当前角色。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum NodeRole {
    Standalone,
    Follower,
    Candidate,
    Leader,
}

/// 节点与集群运行状态快照。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClusterStatus {
    pub node_id: NodeId,
    pub role: NodeRole,
    pub current_term: Term,
    pub leader_id: Option<NodeId>,
    pub commit_index: LogIndex,
    pub last_applied: LogIndex,
    pub last_log_index: LogIndex,
    pub last_snapshot_index: LogIndex,
    pub accepting_writes: bool,
}

impl ClusterStatus {
    /// 节点当前是否具备服务能力（单机模式或集群已有明确 Leader 且处于接受请求状态）。
    pub fn is_healthy(&self) -> bool {
        if !self.accepting_writes {
            return false;
        }
        match self.role {
            NodeRole::Standalone | NodeRole::Leader => true,
            NodeRole::Follower => self.leader_id.is_some(),
            NodeRole::Candidate => false,
        }
    }
}
