use super::key::RenderKey;
use crate::block::ListKey;

/// 零分配事件作用域哈希构造器（64 位强雪崩混合）。
#[derive(Clone, Copy, Debug)]
pub struct ScopeHasher(u64);

impl ScopeHasher {
    #[inline]
    const fn new(seed: u64) -> Self {
        Self(seed)
    }

    #[inline]
    fn mix_u64(&mut self, v: u64) {
        let mut x = self.0 ^ v.wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        self.0 = x ^ (x >> 31);
    }

    #[inline]
    fn write_bytes(&mut self, bytes: &[u8]) {
        let (chunks, rem) = bytes.as_chunks::<8>();
        for &chunk in chunks {
            self.mix_u64(u64::from_le_bytes(chunk));
        }
        if !rem.is_empty() {
            let mut tail = [0u8; 8];
            tail[..rem.len()].copy_from_slice(rem);
            self.mix_u64(u64::from_le_bytes(tail) ^ ((rem.len() as u64) << 56));
        }
    }

    #[inline]
    pub fn write_u64_key(&mut self, value: u64) {
        self.mix_u64(0x5555_0001);
        self.mix_u64(value);
    }

    #[inline]
    pub fn write_i64_key(&mut self, value: i64) {
        self.mix_u64(0x4949_0002);
        self.mix_u64(value as u64);
    }

    #[inline]
    pub fn write_str_key(&mut self, value: &str) {
        self.mix_u64(0x5353_0003 ^ (value.len() as u64));
        self.write_bytes(value.as_bytes());
    }

    #[inline]
    pub fn write_list_key(&mut self, key: &ListKey) {
        match key {
            ListKey::UInt(v) => self.write_u64_key(*v),
            ListKey::Int(v) => self.write_i64_key(*v),
            ListKey::Str(s) => self.write_str_key(s),
        }
    }

    #[inline]
    const fn finish(self) -> u64 {
        self.0
    }
}

/// 零堆分配事件作用域指纹：区分条件分支、`@for` 多行与多子组件实例的同模板事件处理器。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct EventScope {
    hash: u64,
    scoped: bool,
}

impl Default for EventScope {
    #[inline]
    fn default() -> Self {
        Self::ROOT
    }
}

impl EventScope {
    pub const ROOT: Self = Self {
        hash: 0x243f_6a88_85a3_08d3,
        scoped: false,
    };

    #[inline]
    pub fn enter_branch(self, slot_id: u32, branch_id: u32) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4242_0004);
        h.mix_u64((u64::from(slot_id) << 32) | u64::from(branch_id));
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_keyed<K: RenderKey + ?Sized>(self, slot_id: u32, key: &K) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4b4b_0005 ^ u64::from(slot_id));
        key.hash_into_scope(&mut h);
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_keyed_list_key(self, slot_id: u32, key: &ListKey) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4b4b_0005 ^ u64::from(slot_id));
        h.write_list_key(key);
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_component(self, slot_id: u32) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4343_0006 ^ u64::from(slot_id));
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub fn enter_dynamic(self, slot_id: u32) -> Self {
        let mut h = ScopeHasher::new(self.hash);
        h.mix_u64(0x4444_0007 ^ u64::from(slot_id));
        Self {
            hash: h.finish(),
            scoped: true,
        }
    }

    #[inline]
    pub const fn handler_id(self, local_id: u32) -> u32 {
        if !self.scoped {
            return local_id;
        }
        self.scoped_handler_id(local_id)
    }

    #[inline]
    pub(super) const fn scoped_handler_id(self, local_id: u32) -> u32 {
        let mut x = self.hash ^ (local_id as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        ((x as u32) ^ ((x >> 32) as u32)) | 0x8000_0000
    }
}
