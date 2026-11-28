use super::state::sync_frame_sequence;
use super::sync_health::PeerFrame;
use super::{decode_evict, decode_put, decode_sync, PresenceRuntime};
use crate::fabric::{Envelope, NodeId, Reject};
use crate::presence::types::SyncFrame;

/// Presence 控制帧的校验与分派：先确认 envelope 的 source 与 generation 与 payload 自称一致，且 sequence 没有超出墙钟允许的领先量，再交给 state 的 LWW 应用路径。
impl PresenceRuntime {
    pub fn validate_put(&self, env: &Envelope) -> Result<(), Reject> {
        let put = self.decoded(decode_put(&env.payload), PeerFrame::Put)?;
        self.validate_source(env, put.node, put.generation, put.seq)
    }

    pub fn validate_evict(&self, env: &Envelope) -> Result<(), Reject> {
        let evict = self.decoded(decode_evict(&env.payload), PeerFrame::Evict)?;
        self.validate_source(env, evict.node, evict.generation, evict.seq)
    }

    pub fn validate_sync(&self, env: &Envelope) -> Result<(), Reject> {
        let frame = self.decoded(decode_sync(&env.payload), PeerFrame::Sync)?;
        self.validate_sync_frame(env, &frame)
    }

    pub fn apply_put(&self, env: &Envelope) -> Result<(), Reject> {
        let put = self.decoded(decode_put(&env.payload), PeerFrame::Put)?;
        self.validate_source(env, put.node, put.generation, put.seq)?;
        self.apply_put_value(put)
    }

    pub fn apply_evict(&self, env: &Envelope) -> Result<(), Reject> {
        let evict = self.decoded(decode_evict(&env.payload), PeerFrame::Evict)?;
        self.validate_source(env, evict.node, evict.generation, evict.seq)?;
        self.apply_evict_value(evict)
    }

    pub fn apply_sync(&self, env: &Envelope) -> Result<(), Reject> {
        let frame = self.decoded(decode_sync(&env.payload), PeerFrame::Sync)?;
        self.validate_sync_frame(env, &frame)?;
        self.apply_sync_frame(frame)
    }

    fn validate_sync_frame(&self, env: &Envelope, frame: &SyncFrame) -> Result<(), Reject> {
        let (node, generation, count) = sync_identity(frame);
        self.validate_source(env, node, generation, sync_frame_sequence(frame))?;
        if count.is_some_and(|count| count > self.max_owner_routes()) {
            return Err(Reject::TooLarge);
        }
        Ok(())
    }

    fn decoded<T>(&self, frame: Option<T>, kind: PeerFrame) -> Result<T, Reject> {
        frame.ok_or_else(|| {
            self.sync_health.record_decode_reject(kind);
            Reject::NoRoute
        })
    }

    fn validate_source(
        &self,
        env: &Envelope,
        claimed: u128,
        generation: u64,
        sequence: u64,
    ) -> Result<(), Reject> {
        if env.source != Some(NodeId(claimed)) || env.source_generation != Some(generation) {
            return Err(Reject::NoRoute);
        }
        if !self.sequence_admissible(sequence) {
            self.sync_health
                .record_sequence_ahead_reject(NodeId(claimed));
            return Err(Reject::NoRoute);
        }
        Ok(())
    }
}

fn sync_identity(frame: &SyncFrame) -> (u128, u64, Option<u64>) {
    match frame {
        SyncFrame::Begin {
            node,
            generation,
            count,
            ..
        }
        | SyncFrame::End {
            node,
            generation,
            count,
            ..
        } => (*node, *generation, Some(*count)),
        SyncFrame::Entry {
            node, generation, ..
        }
        | SyncFrame::Empty {
            node, generation, ..
        }
        | SyncFrame::Disconnect {
            node, generation, ..
        } => (*node, *generation, None),
        // 跟踪快照的条数上限在解码时已按 `MAX_TRACKED_PRESENCES` 校验，与路由上限无关。
        SyncFrame::Topic(frame) => {
            let (node, generation) = frame.identity();
            (node, generation, None)
        }
    }
}
