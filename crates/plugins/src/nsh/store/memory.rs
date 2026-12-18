use crate::delivery::MemoryDeliveryStore;

/// 零依赖内存 [`NshStore`](super::NshStore) 实现（委托 [`MemoryDeliveryStore`]），适用于单测与本地开发。
#[derive(Default)]
pub struct MemoryNshStore {
    pub(super) inner: MemoryDeliveryStore,
}

impl MemoryNshStore {
    pub fn new() -> Self {
        Self::default()
    }
}
