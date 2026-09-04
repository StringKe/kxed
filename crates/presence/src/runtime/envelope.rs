use super::*;

/// Presence 控制帧的校验与分派：先确认 envelope 的 source 与 generation 与 payload 自称一致，
/// 再交给 state 的 LWW 应用路径，避免任何节点替别人写路由。
impl PresenceRuntime {
    pub fn validate_put(&self, env: &Envelope) -> Result<(), Reject> {
        let put = decode_put(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, put.node, put.generation)
    }

    pub fn validate_evict(&self, env: &Envelope) -> Result<(), Reject> {
        let evict = decode_evict(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, evict.node, evict.generation)
    }

    pub fn validate_sync(&self, env: &Envelope) -> Result<(), Reject> {
        let frame = decode_sync(&env.payload).ok_or(Reject::NoRoute)?;
        let (node, generation, count) = sync_identity(&frame);
        self.validate_source(env, node, generation)?;
        if count.is_some_and(|count| count > PRESENCE_OWNER_ROUTE_CAPACITY) {
            return Err(Reject::TooLarge);
        }
        Ok(())
    }

    pub fn apply_put(&self, env: &Envelope) -> Result<(), Reject> {
        let put = decode_put(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, put.node, put.generation)?;
        self.apply_put_value(put)
    }

    pub fn apply_evict(&self, env: &Envelope) -> Result<(), Reject> {
        let evict = decode_evict(&env.payload).ok_or(Reject::NoRoute)?;
        self.validate_source(env, evict.node, evict.generation)?;
        self.apply_evict_value(evict)
    }

    pub fn apply_sync(&self, env: &Envelope) -> Result<(), Reject> {
        let frame = decode_sync(&env.payload).ok_or(Reject::NoRoute)?;
        let (node, generation, count) = sync_identity(&frame);
        self.validate_source(env, node, generation)?;
        if count.is_some_and(|count| count > PRESENCE_OWNER_ROUTE_CAPACITY) {
            return Err(Reject::TooLarge);
        }
        self.apply_sync_frame(frame)
    }

    fn validate_source(
        &self,
        env: &Envelope,
        claimed: u128,
        generation: u64,
    ) -> Result<(), Reject> {
        (env.source == Some(NodeId(claimed)) && env.source_generation == Some(generation))
            .then_some(())
            .ok_or(Reject::NoRoute)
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
        } => (*node, *generation, None),
    }
}
