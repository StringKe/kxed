use kxed_core::{fnv1a64, wire_shapes, WireShape, WireSurface};
use std::collections::BTreeMap;

/// 各面都共用 Fabric kind，按 (surface, identity, version) 落在宿主命名空间，
/// 最高字节放 surface，保证落在 `u16::MAX` 之上且各面互不重叠；接收侧按这个 id 比对对端形状。
pub(crate) fn declared() -> Vec<kxed_fabric::WireShape> {
    let mut table = BTreeMap::new();
    for shape in wire_shapes() {
        let id = shape_id(shape);
        table.entry(id).or_insert_with(|| effective_shape(shape));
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

/// Resident 的消息由各自的 `#[handles]` 登记，宏展开 `#[resident]` 时还看不到，形状在这里按命名空间拼上消息表。
fn effective_shape(shape: &WireShape) -> u64 {
    match shape.surface {
        WireSurface::Resident => kxed_resident::resident_wire_shape(shape.identity, shape.shape),
        _ => shape.shape,
    }
}

fn shape_id(shape: &WireShape) -> u64 {
    host_id(shape.surface, shape.identity, shape.version)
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
