//! 宏为每个跨进程声明登记的 wire 形状指纹。kernel 只负责收集与枚举，比对由 Fabric 握手后交换整张表完成。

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

/// FNV-1a 64：与宏内的形状指纹共用 `kxed_duration::fnv1a64`，交换表的 id 也用它。
#[doc(hidden)]
pub use kxed_duration::fnv1a64;
