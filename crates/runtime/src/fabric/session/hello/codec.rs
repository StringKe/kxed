use crate::fabric::session::{PeerHello, HELLO_LEN};
use crate::fabric::types::{NodeId, ProcessCapabilities};
use crate::fabric::wire_shape::{FabricWireShape, WireShapes, MAX_WIRE_SHAPES};
use crate::fabric::TaskAdmissionGates;

pub(super) const SHAPE_COUNT: usize = 2;
pub(super) const SHAPE_ENTRY: usize = 16;

fn invalid(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

/// 28 字节定长部分之后是 u16 LE 条目数与 n 条 (u64 LE id, u64 LE shape)；magic 与版本在明文 preamble 里。
pub(crate) fn encode_hello(hello: PeerHello, shapes: &WireShapes) -> Vec<u8> {
    let mut bytes = vec![0u8; HELLO_LEN];
    bytes[..3].copy_from_slice(&hello.capabilities.bits().to_le_bytes()[..3]);
    bytes[3..19].copy_from_slice(&hello.node.to_le_bytes());
    bytes[19..27].copy_from_slice(&hello.generation.to_le_bytes());
    bytes[27] = hello.task_gates.bits();
    let count =
        u16::try_from(shapes.len()).expect("wire shape table is bounded by MAX_WIRE_SHAPES");
    bytes.reserve(SHAPE_COUNT + shapes.len() * SHAPE_ENTRY);
    bytes.extend_from_slice(&count.to_le_bytes());
    for shape in shapes.as_slice() {
        bytes.extend_from_slice(&shape.id.to_le_bytes());
        bytes.extend_from_slice(&shape.shape.to_le_bytes());
    }
    bytes
}

pub(crate) fn decode_hello(bytes: &[u8]) -> std::io::Result<(PeerHello, WireShapes)> {
    if bytes.len() < HELLO_LEN + SHAPE_COUNT {
        return Err(invalid("truncated fabric hello"));
    }
    let bits = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], 0]);
    let capabilities = ProcessCapabilities::from_bits(bits)
        .ok_or_else(|| invalid("invalid fabric capabilities"))?;
    let task_gates = TaskAdmissionGates::from_bits(bytes[27])
        .ok_or_else(|| invalid("invalid Task admission gates"))?;
    let mut node = [0u8; 16];
    node.copy_from_slice(&bytes[3..19]);
    let mut generation = [0u8; 8];
    generation.copy_from_slice(&bytes[19..27]);
    let hello = PeerHello {
        node: NodeId(u128::from_le_bytes(node)),
        generation: u64::from_le_bytes(generation),
        capabilities,
        task_gates,
    };
    Ok((hello, decode_shapes(&bytes[HELLO_LEN..])?))
}

pub(super) fn shape_count(prefix: [u8; SHAPE_COUNT]) -> std::io::Result<usize> {
    let count = usize::from(u16::from_le_bytes(prefix));
    if count > MAX_WIRE_SHAPES {
        return Err(invalid("fabric wire shape table exceeds its limit"));
    }
    Ok(count)
}

fn decode_shapes(trailer: &[u8]) -> std::io::Result<WireShapes> {
    let count = shape_count([trailer[0], trailer[1]])?;
    let entries = &trailer[SHAPE_COUNT..];
    if entries.len() != count * SHAPE_ENTRY {
        return Err(invalid(
            "fabric wire shape table length does not match its count",
        ));
    }
    let mut shapes = Vec::with_capacity(count);
    let (entries, _) = entries.as_chunks::<SHAPE_ENTRY>();
    for entry in entries {
        let (id, shape) = entry.split_at(8);
        let id = u64::from_le_bytes(id.try_into().expect("8-byte id"));
        let shape = u64::from_le_bytes(shape.try_into().expect("8-byte shape"));
        if shapes
            .last()
            .is_some_and(|previous: &FabricWireShape| previous.id >= id)
        {
            return Err(invalid("fabric wire shape ids are not strictly ascending"));
        }
        shapes.push(FabricWireShape { id, shape });
    }
    Ok(WireShapes::from_ascending(shapes))
}
