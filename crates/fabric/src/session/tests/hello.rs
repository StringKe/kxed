use super::*;

#[test]
fn hello_v5_carries_generation_capabilities_and_task_gates() {
    let hello = PeerHello {
        node: NodeId(9),
        generation: 42,
        capabilities: NodeCapabilities::PUBLIC_CONNECTIONS | NodeCapabilities::TASK_SCHEDULING,
        task_gates: TaskAdmissionGates::INTERNAL_WORK,
    };
    let encoded = encode_hello(hello);
    assert_eq!(encoded[4], 5);
    assert_eq!(&encoded[5..8], &[5, 0, 0]);
    assert_eq!(encoded[32], TaskAdmissionGates::INTERNAL_WORK.bits());
    assert_eq!(decode_hello(encoded).unwrap(), hello);
}

#[test]
fn hello_rejects_unknown_capability_bits_and_old_versions() {
    let hello = PeerHello {
        node: NodeId(9),
        generation: 42,
        capabilities: NodeCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    };
    let mut unknown = encode_hello(hello);
    unknown[6] = 1;
    assert_eq!(
        decode_hello(unknown).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );

    let mut old = encode_hello(hello);
    old[4] = 4;
    assert_eq!(
        decode_hello(old).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );

    let mut unknown_gates = encode_hello(hello);
    unknown_gates[32] = 4;
    assert_eq!(
        decode_hello(unknown_gates).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );
}

#[test]
fn capabilities_use_a_canonical_bounded_gossip_value() {
    let capabilities = NodeCapabilities::PUBLIC_CONNECTIONS | NodeCapabilities::TASK_SCHEDULING;
    assert_eq!(
        crate::membership::capability_gossip_value(capabilities),
        "000005"
    );
    assert_eq!(
        crate::membership::parse_capabilities("000005"),
        Some(capabilities)
    );
    assert_eq!(crate::membership::parse_capabilities("00000A"), None);
    assert_eq!(crate::membership::parse_capabilities("5"), None);
    assert_eq!(crate::membership::parse_capabilities("000008"), None);
    assert_eq!(NodeCapabilities::from_bits(1 << 23), None);
}
