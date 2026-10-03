use super::check_hello_version;
use crate::session::{PeerHello, HELLO_LEN, HELLO_MAGIC, HELLO_VERSION};
use crate::types::{NodeCapabilities, NodeId};
use crate::wire_shape::{WireShape, WireShapes, MAX_WIRE_SHAPES};
use crate::TaskAdmissionGates;
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

pub(crate) const HELLO_MAGIC_PLAIN: [u8; 4] = HELLO_MAGIC;
pub(crate) const HELLO_MAGIC_AUTH: [u8; 4] = *b"KXEA";
/// magic 与 version：先读这 5 字节，别的版本改了 Hello 长度时也能报出版本不一致，而不是读超时或 EOF。
pub(super) const HELLO_HEAD: usize = 5;
const SHAPE_COUNT: usize = 2;
const SHAPE_ENTRY: usize = 16;

fn invalid(message: &'static str) -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidData, message)
}

/// 33 字节定长部分之后是 u16 LE 条目数与 n 条 (u64 LE id, u64 LE shape)。
pub(crate) fn encode_hello_with_magic(
    hello: PeerHello,
    magic: [u8; 4],
    shapes: &WireShapes,
) -> Vec<u8> {
    let mut bytes = vec![0u8; HELLO_LEN];
    bytes[..4].copy_from_slice(&magic);
    bytes[4] = HELLO_VERSION;
    bytes[5..8].copy_from_slice(&hello.capabilities.bits().to_le_bytes()[..3]);
    bytes[8..24].copy_from_slice(&hello.node.to_le_bytes());
    bytes[24..32].copy_from_slice(&hello.generation.to_le_bytes());
    bytes[32] = hello.task_gates.bits();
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

pub(crate) fn decode_hello_with_magic(
    bytes: &[u8],
    expected_magic: [u8; 4],
) -> std::io::Result<(PeerHello, WireShapes)> {
    if bytes.len() < HELLO_HEAD || bytes[..4] != expected_magic {
        return Err(invalid("invalid fabric hello"));
    }
    check_hello_version(bytes[4])?;
    if bytes.len() < HELLO_LEN + SHAPE_COUNT {
        return Err(invalid("truncated fabric hello"));
    }
    let bits = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], 0]);
    let capabilities =
        NodeCapabilities::from_bits(bits).ok_or_else(|| invalid("invalid fabric capabilities"))?;
    let task_gates = TaskAdmissionGates::from_bits(bytes[32])
        .ok_or_else(|| invalid("invalid Task admission gates"))?;
    let mut node = [0u8; 16];
    node.copy_from_slice(&bytes[8..24]);
    let mut generation = [0u8; 8];
    generation.copy_from_slice(&bytes[24..32]);
    let hello = PeerHello {
        node: NodeId(u128::from_le_bytes(node)),
        generation: u64::from_le_bytes(generation),
        capabilities,
        task_gates,
    };
    Ok((hello, decode_shapes(&bytes[HELLO_LEN..])?))
}

fn shape_count(prefix: [u8; SHAPE_COUNT]) -> std::io::Result<usize> {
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
            .is_some_and(|previous: &WireShape| previous.id >= id)
        {
            return Err(invalid("fabric wire shape ids are not strictly ascending"));
        }
        shapes.push(WireShape { id, shape });
    }
    Ok(WireShapes::from_ascending(shapes))
}

/// 读完已校验过 magic 与 version 的 Hello 余下部分，返回完整原始字节供解码与 PSK transcript 使用。
pub(super) async fn read_hello_rest(
    stream: &mut TcpStream,
    head: [u8; HELLO_HEAD],
) -> std::io::Result<Vec<u8>> {
    let mut bytes = vec![0u8; HELLO_LEN + SHAPE_COUNT];
    bytes[..HELLO_HEAD].copy_from_slice(&head);
    stream.read_exact(&mut bytes[HELLO_HEAD..]).await?;
    let count = shape_count([bytes[HELLO_LEN], bytes[HELLO_LEN + 1]])?;
    let fixed = bytes.len();
    bytes.resize(fixed + count * SHAPE_ENTRY, 0);
    stream.read_exact(&mut bytes[fixed..]).await?;
    Ok(bytes)
}
