//! 宏为每个跨进程声明登记的 wire 形状指纹。kernel 只负责收集与枚举，
//! 比对由 Fabric 握手后交换整张表完成。

/// 指纹所属的声明面；数值进入跨进程交换的表，不能重排。
#[doc(hidden)]
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WireSurface {
    Task = 1,
    Dispatch = 2,
    Event = 3,
    Resident = 4,
}

#[doc(hidden)]
#[derive(Debug)]
pub struct WireShape {
    pub surface: WireSurface,
    pub identity: &'static str,
    pub version: u32,
    pub shape: u64,
}

inventory::collect!(WireShape);

#[doc(hidden)]
pub fn wire_shapes() -> impl Iterator<Item = &'static WireShape> {
    inventory::iter::<WireShape>.into_iter()
}

/// FNV-1a 64：与宏内的形状指纹同一算法，交换表的 id 也用它，两端只需比较相等。
#[doc(hidden)]
pub const fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    let mut offset = 0;
    while offset < bytes.len() {
        hash ^= bytes[offset] as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        offset += 1;
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::fnv1a64;

    #[test]
    fn fnv1a64_matches_reference_vectors() {
        assert_eq!(fnv1a64(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a64(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(fnv1a64(b"foobar"), 0x8594_4171_f739_67e8);
    }
}
