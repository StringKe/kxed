use std::sync::Arc;

const PREFIX_LEN: usize = 18;
const ID_LEN: usize = PREFIX_LEN + 16;

/// request id 的进程前缀：node id 高 32 位与 generation 低 32 位。跨副本日志按前缀即可定位进程，
/// 同一 node 重启后 generation 变化，序号从 0 重来也不会与上一代撞号。
pub(crate) struct RequestIdPrefix([u8; PREFIX_LEN]);

impl RequestIdPrefix {
    pub(crate) fn new(node: u128, generation: u64) -> Self {
        let mut prefix = [b'-'; PREFIX_LEN];
        let node = ((node >> 96) as u32).to_be_bytes();
        let generation = (generation as u32).to_be_bytes();
        const_hex::encode_to_slice(node, &mut prefix[..8]).expect("8 hex digits fit a u32");
        const_hex::encode_to_slice(generation, &mut prefix[9..17]).expect("8 hex digits fit a u32");
        Self(prefix)
    }

    /// `<node8>-<gen8>-<seq016x>`，在栈上拼出再一次性分配 `Arc<str>`。
    pub(crate) fn next(&self, seq: u64) -> Arc<str> {
        let mut text = [0_u8; ID_LEN];
        text[..PREFIX_LEN].copy_from_slice(&self.0);
        const_hex::encode_to_slice(seq.to_be_bytes(), &mut text[PREFIX_LEN..])
            .expect("16 hex digits fit a u64");
        Arc::from(std::str::from_utf8(&text).expect("hex request IDs are ASCII"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_carry_the_node_and_generation_prefix() {
        let prefix = RequestIdPrefix::new((0xdead_beef_u128 << 96) | 7, 0x1_0000_00ff);
        assert_eq!(&*prefix.next(0xabc), "deadbeef-000000ff-0000000000000abc");
        assert_eq!(prefix.next(u64::MAX).len(), ID_LEN);
    }
}
