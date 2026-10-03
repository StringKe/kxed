use crate::DispatchReg;
use kxed_core::{fnv1a64, wire_shapes, WireShape, WireSurface};
use std::collections::BTreeMap;

/// `#[dispatch]` 用自己的 Fabric kind 作 id，由 Fabric 在发送与入站时直接执行；
/// Task、Event、Resident 共用 Fabric kind，按 (surface, identity, version) 落在宿主命名空间，
/// 最高字节放 surface，保证落在 `u16::MAX` 之上且各面互不重叠。
pub(crate) fn declared() -> Vec<kxed_fabric::WireShape> {
    let mut table = BTreeMap::new();
    for shape in wire_shapes() {
        let Some(id) = shape_id(shape) else { continue };
        table.entry(id).or_insert(shape.shape);
    }
    table
        .into_iter()
        .map(|(id, shape)| kxed_fabric::WireShape { id, shape })
        .collect()
}

pub(crate) fn host_id(surface: WireSurface, identity: &str, version: u32) -> u64 {
    let digest = fnv1a64(format!("{identity}:{version}").as_bytes());
    ((surface as u64) << 56) | (digest & 0x00FF_FFFF_FFFF_FFFF)
}

fn shape_id(shape: &WireShape) -> Option<u64> {
    match shape.surface {
        WireSurface::Dispatch => inventory::iter::<DispatchReg>
            .into_iter()
            .find(|reg| reg.name == shape.identity && reg.version == shape.version)
            .map(|reg| u64::from(reg.kind)),
        surface => Some(host_id(surface, shape.identity, shape.version)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_ids_stay_above_fabric_kinds_and_apart_per_surface() {
        let task = host_id(WireSurface::Task, "a", 1);
        let event = host_id(WireSurface::Event, "a", 1);
        assert!(task > u64::from(u16::MAX));
        assert_ne!(task, event);
        assert_ne!(task, host_id(WireSurface::Task, "a", 2));
    }

    #[test]
    fn declared_table_is_strictly_ascending() {
        let table = declared();
        assert!(table.windows(2).all(|pair| pair[0].id < pair[1].id));
    }
}
