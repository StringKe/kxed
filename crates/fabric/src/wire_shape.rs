//! HELLO 形状表：两端按 id 逐项比对 payload 的类型形状指纹，只拒绝两端都声明且
//! 不同的项，新增 kind 不影响其余流量。布局与 id 命名空间见 `docs/FABRIC-TRANSPORT.md`。

use crate::config::ConfigError;
use crate::types::KIND_RESERVED;
use std::sync::Arc;

/// 一个可比对的 wire 面。`KIND_RESERVED < id <= u16::MAX` 是 Fabric kind，
/// 由 Fabric 在选 peer、定向发送与入站时自动执行；更大的 id 属于宿主命名空间，只交换与查询。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct WireShape {
    pub id: u64,
    pub shape: u64,
}

/// 握手前每条连接最多缓冲 `2 + 16 × MAX_WIRE_SHAPES` 字节，乘以握手并发上限即内存上界。
pub const MAX_WIRE_SHAPES: usize = 4096;

/// 按 id 严格升序、无重复的形状表。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct WireShapes(Arc<[WireShape]>);

impl Default for WireShapes {
    fn default() -> Self {
        Self(Arc::from(Vec::new()))
    }
}

impl WireShapes {
    pub(crate) fn new(mut shapes: Vec<WireShape>) -> Result<Self, ConfigError> {
        if shapes.len() > MAX_WIRE_SHAPES {
            return Err(ConfigError::Invalid(format!(
                "fabric wire shape table has {} entries, at most {MAX_WIRE_SHAPES} are allowed",
                shapes.len()
            )));
        }
        shapes.sort_unstable_by_key(|shape| shape.id);
        if let Some(reserved) = shapes
            .first()
            .filter(|shape| shape.id <= u64::from(KIND_RESERVED))
        {
            return Err(ConfigError::Invalid(format!(
                "fabric wire shape id {} belongs to a Fabric control kind",
                reserved.id
            )));
        }
        if let Some(pair) = shapes.windows(2).find(|pair| pair[0].id == pair[1].id) {
            return Err(ConfigError::Invalid(format!(
                "fabric wire shape table declares id {} twice",
                pair[0].id
            )));
        }
        Ok(Self(shapes.into()))
    }

    /// 解码侧已逐项校验过升序与条目上限。
    pub(crate) fn from_ascending(shapes: Vec<WireShape>) -> Self {
        debug_assert!(shapes.windows(2).all(|pair| pair[0].id < pair[1].id));
        Self(shapes.into())
    }

    pub(crate) fn as_slice(&self) -> &[WireShape] {
        &self.0
    }

    pub(crate) fn len(&self) -> usize {
        self.0.len()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 两表都声明且形状不同的 id，升序。
    pub(crate) fn mismatches(&self, remote: &WireShapes) -> Box<[u64]> {
        let (mut local, mut remote) = (self.0.iter().peekable(), remote.0.iter().peekable());
        let mut mismatched = Vec::new();
        while let (Some(left), Some(right)) = (local.peek(), remote.peek()) {
            match left.id.cmp(&right.id) {
                std::cmp::Ordering::Less => {
                    local.next();
                }
                std::cmp::Ordering::Greater => {
                    remote.next();
                }
                std::cmp::Ordering::Equal => {
                    if left.shape != right.shape {
                        mismatched.push(left.id);
                    }
                    local.next();
                    remote.next();
                }
            }
        }
        mismatched.into_boxed_slice()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shape(id: u64, shape: u64) -> WireShape {
        WireShape { id, shape }
    }

    #[test]
    fn a_table_is_sorted_and_refuses_duplicates_and_oversize() {
        let table = WireShapes::new(vec![shape(41, 1), shape(40, 2)]).unwrap();
        assert_eq!(table.as_slice(), &[shape(40, 2), shape(41, 1)]);
        let duplicate = WireShapes::new(vec![shape(40, 1), shape(40, 2)]).unwrap_err();
        assert!(duplicate.to_string().contains("id 40 twice"), "{duplicate}");
        let oversize = (0..=MAX_WIRE_SHAPES as u64)
            .map(|id| shape(id + 100, 0))
            .collect();
        assert!(WireShapes::new(oversize).is_err());
        let control = WireShapes::new(vec![shape(u64::from(KIND_RESERVED), 1)]).unwrap_err();
        assert!(
            control.to_string().contains("Fabric control kind"),
            "{control}"
        );
    }

    #[test]
    fn only_ids_declared_on_both_ends_with_different_shapes_mismatch() {
        let local = WireShapes::new(vec![shape(40, 1), shape(41, 7), shape(1 << 56, 3)]).unwrap();
        let remote = WireShapes::new(vec![
            shape(40, 2),
            shape(41, 7),
            shape(42, 9),
            shape(1 << 56, 4),
        ])
        .unwrap();
        assert_eq!(&*local.mismatches(&remote), &[40, 1 << 56]);
        assert!(local.mismatches(&WireShapes::default()).is_empty());
    }
}
