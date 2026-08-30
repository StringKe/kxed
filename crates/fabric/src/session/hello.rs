use super::*;

pub async fn exchange_hello(
    stream: &mut TcpStream,
    local: PeerHello,
) -> std::io::Result<PeerHello> {
    let local_bytes = encode_hello(local);
    stream.write_all(&local_bytes).await?;
    let mut remote_bytes = [0u8; HELLO_LEN];
    stream.read_exact(&mut remote_bytes).await?;
    decode_hello(remote_bytes)
}

pub(super) fn encode_hello(hello: PeerHello) -> [u8; HELLO_LEN] {
    let mut bytes = [0u8; HELLO_LEN];
    bytes[..4].copy_from_slice(&HELLO_MAGIC);
    bytes[4] = HELLO_VERSION;
    bytes[5..8].copy_from_slice(&hello.capabilities.bits().to_le_bytes()[..3]);
    bytes[8..24].copy_from_slice(&hello.node.to_le_bytes());
    bytes[24..32].copy_from_slice(&hello.generation.to_le_bytes());
    bytes[32] = hello.task_gates.bits();
    bytes
}

pub(super) fn decode_hello(bytes: [u8; HELLO_LEN]) -> std::io::Result<PeerHello> {
    if bytes[..4] != HELLO_MAGIC || bytes[4] != HELLO_VERSION {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid fabric hello",
        ));
    }
    let bits = u32::from_le_bytes([bytes[5], bytes[6], bytes[7], 0]);
    let Some(capabilities) = NodeCapabilities::from_bits(bits) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid fabric capabilities",
        ));
    };
    let Some(task_gates) = TaskAdmissionGates::from_bits(bytes[32]) else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid Task admission gates",
        ));
    };
    let mut node = [0u8; 16];
    node.copy_from_slice(&bytes[8..24]);
    let mut generation = [0u8; 8];
    generation.copy_from_slice(&bytes[24..32]);
    Ok(PeerHello {
        node: NodeId(u128::from_le_bytes(node)),
        generation: u64::from_le_bytes(generation),
        capabilities,
        task_gates,
    })
}
