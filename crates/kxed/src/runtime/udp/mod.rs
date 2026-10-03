pub(super) mod bindings;
pub(super) mod drops;

use super::types::Runtime;
use crate::{Bytes, Reject, UdpFrameSink, Uid, MAX_UDP_PAYLOAD};
#[cfg(test)]
use bindings::UDP_BINDING_SHARDS;
use bindings::{UdpBinding, UDP_EXPIRY_BATCH};
use std::net::SocketAddr;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Instant;

impl Runtime {
    pub(crate) fn push_udp(
        &self,
        src: SocketAddr,
        bytes: Bytes,
    ) -> std::result::Result<(), Reject> {
        if bytes.len() > MAX_UDP_PAYLOAD {
            return Err(Reject::TooLarge);
        }
        let sender = self.udp_out.load_full().ok_or(Reject::Closed)?;
        sender.try_send(src, bytes)
    }

    pub(crate) fn bind_udp(
        self: &Arc<Self>,
        src: SocketAddr,
        uid: Uid,
    ) -> std::result::Result<(), Reject> {
        if uid.0.len() > kxed_presence::MAX_UID_BYTES {
            self.udp_bindings.record_too_large_reject();
            return Err(Reject::TooLarge);
        }
        let udp_out = self.udp_out.load_full().ok_or_else(|| {
            self.udp_bindings.record_closed_reject();
            Reject::Closed
        })?;
        if !self.udp_bindings.open.load(Ordering::Acquire) {
            self.udp_bindings.record_closed_reject();
            return Err(Reject::Closed);
        }

        let lifecycle = self.udp_bindings.lifecycle.read();
        if !self.udp_bindings.open.load(Ordering::Acquire) {
            self.udp_bindings.record_closed_reject();
            return Err(Reject::Closed);
        }
        let mut bindings = self.udp_bindings.shard(&src).lock();
        // 应用常按数据报重复 bind 同一 uid；重新登记会每包广播一次 Presence Put。
        if let Some(current) = bindings.get_mut(&src) {
            if current.uid == uid && !current.is_terminated() {
                current.last_seen = Instant::now();
                return Ok(());
            }
        }
        let added = !bindings.contains_key(&src);
        if added && !self.udp_bindings.try_reserve_new() {
            self.udp_bindings.record_capacity_reject();
            return Err(Reject::Busy);
        }

        let id = self.presence.conns.alloc();
        let sink = UdpFrameSink::new(src, udp_out);
        let terminated = sink.termination();
        if let Err(error) =
            self.presence
                .bind_user_with_limit(uid.clone(), id, sink, MAX_UDP_PAYLOAD)
        {
            if added {
                self.udp_bindings.release(1);
            }
            if let Err(rollback) = self.presence.unbind_user(&uid, id) {
                tracing::warn!(?rollback, "failed UDP bind rollback was partial");
            }
            return Err(error);
        }
        let old = bindings.insert(
            src,
            UdpBinding {
                uid,
                id,
                last_seen: Instant::now(),
                terminated,
            },
        );
        // 插入与计数必须共用分片锁，过期扫描和 shutdown 才不会先移除尚未计数的绑定。
        if added {
            self.connection_count_add(1);
        }
        drop(bindings);
        drop(lifecycle);
        if added {
            self.publish_connection_count();
        }
        if let Some(old) = old {
            if let Err(error) = self.presence.unbind_user(&old.uid, old.id) {
                tracing::warn!(?error, "UDP address rebind presence eviction was partial");
            }
        }
        Ok(())
    }

    /// 来源已经过 `bind` 且未被抢占：业务已认证它，回复不再受反放大预算约束。
    pub(crate) fn udp_bound(&self, src: SocketAddr) -> bool {
        self.udp_bindings
            .shard(&src)
            .lock()
            .get(&src)
            .is_some_and(|binding| !binding.is_terminated())
    }

    pub(crate) fn touch_udp(&self, src: SocketAddr) {
        if !self.udp_bindings.open.load(Ordering::Relaxed) {
            return;
        }
        {
            let mut shard = self.udp_bindings.shard(&src).lock();
            let Some(binding) = shard.get_mut(&src) else {
                return;
            };
            if !binding.is_terminated() {
                binding.last_seen = Instant::now();
                return;
            }
        }
        self.evict_terminated_udp(src);
    }

    /// 被单登录抢占的地址继续发包时不能续期，否则它永远占着容量与 connection_count。
    fn evict_terminated_udp(&self, src: SocketAddr) {
        let lifecycle = self.udp_bindings.lifecycle.read();
        if !self.udp_bindings.open.load(Ordering::Acquire) {
            return;
        }
        let mut shard = self.udp_bindings.shard(&src).lock();
        let removed = match shard.get(&src) {
            Some(binding) if binding.is_terminated() => shard.remove(&src),
            _ => None,
        };
        drop(shard);
        let Some(binding) = removed else {
            return;
        };
        self.connection_count_sub(1);
        self.publish_connection_count();
        self.udp_bindings.release(1);
        drop(lifecycle);
        if let Err(error) = self.presence.unbind_user(&binding.uid, binding.id) {
            tracing::warn!(?error, "preempted UDP presence eviction was partial");
        }
    }

    pub(crate) fn collect_expired_udp(
        &self,
        shard_index: usize,
        expired: &mut Vec<UdpBinding>,
    ) -> bool {
        let _lifecycle = self.udp_bindings.lifecycle.read();
        if !self.udp_bindings.open.load(Ordering::Acquire) {
            return false;
        }
        let now = Instant::now();
        let collected = expired.len();
        let mut keys = [None; UDP_EXPIRY_BATCH];
        let mut key_count = 0;
        let mut shard = self.udp_bindings.shards[shard_index].lock();
        for (src, binding) in shard.iter() {
            if now.saturating_duration_since(binding.last_seen) < self.limits.udp_idle_timeout {
                continue;
            }
            keys[key_count] = Some(*src);
            key_count += 1;
            if key_count == UDP_EXPIRY_BATCH {
                break;
            }
        }
        for src in keys.into_iter().take(key_count).flatten() {
            if let Some(binding) = shard.remove(&src) {
                expired.push(binding);
            }
        }
        drop(shard);
        // 计数收尾必须与摘除处在同一个 lifecycle 读守卫内：clear_udp_bindings 拿到写锁后
        // count.swap(0) 会把这批已摘除但还没 release 的 binding 再算一次，connection_count 被扣两遍。
        let removed = expired.len() - collected;
        if removed > 0 {
            self.connection_count_sub(removed as u64);
            self.publish_connection_count();
            self.udp_bindings.release(removed);
        }
        key_count == UDP_EXPIRY_BATCH
    }

    pub(crate) fn finish_expired_udp(&self, expired: &mut Vec<UdpBinding>) {
        for binding in expired.drain(..) {
            if let Err(error) = self.presence.unbind_user(&binding.uid, binding.id) {
                tracing::warn!(?error, "expired UDP presence eviction was partial");
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn expire_udp(&self) {
        let mut expired = Vec::with_capacity(UDP_EXPIRY_BATCH);
        for shard in 0..UDP_BINDING_SHARDS {
            while self.collect_expired_udp(shard, &mut expired) {
                self.finish_expired_udp(&mut expired);
            }
            self.finish_expired_udp(&mut expired);
        }
    }

    pub(crate) fn clear_udp_bindings(&self) {
        self.udp_bindings.open.store(false, Ordering::Release);
        drop(self.udp_out.swap(None));
        let lifecycle = self.udp_bindings.lifecycle.write();
        let removed = self.udp_bindings.count.swap(0, Ordering::AcqRel) as u64;
        for shard in &self.udp_bindings.shards {
            let bindings = std::mem::take(&mut *shard.lock());
            for binding in bindings.into_values() {
                if let Err(error) = self.presence.unbind_user(&binding.uid, binding.id) {
                    tracing::warn!(?error, "shutdown UDP presence eviction was partial");
                }
            }
        }
        drop(lifecycle);
        if removed > 0 {
            self.connection_count_sub(removed);
            self.publish_connection_count();
        }
    }
}
