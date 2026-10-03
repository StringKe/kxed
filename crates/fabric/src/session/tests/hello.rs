use super::*;
use crate::wire_shape::{WireShape, WireShapes, MAX_WIRE_SHAPES};

fn sample() -> PeerHello {
    PeerHello {
        node: NodeId(9),
        generation: 42,
        capabilities: NodeCapabilities::ALL,
        task_gates: TaskAdmissionGates::OPEN,
    }
}

fn table(count: usize) -> WireShapes {
    WireShapes::new(
        (0..count as u64)
            .map(|index| WireShape {
                id: 1_000 + index,
                shape: index * 31,
            })
            .collect(),
    )
    .unwrap()
}

#[test]
fn hello_v7_carries_generation_capabilities_task_gates_and_an_empty_shape_table() {
    let hello = PeerHello {
        capabilities: NodeCapabilities::PUBLIC_CONNECTIONS | NodeCapabilities::TASK_SCHEDULING,
        task_gates: TaskAdmissionGates::INTERNAL_WORK,
        ..sample()
    };
    let encoded = encode_hello(hello, &WireShapes::default());
    assert_eq!(encoded.len(), HELLO_LEN + 2);
    assert_eq!(encoded[4], 7);
    assert_eq!(&encoded[5..8], &[5, 0, 0]);
    assert_eq!(encoded[32], TaskAdmissionGates::INTERNAL_WORK.bits());
    assert_eq!(&encoded[HELLO_LEN..], &[0, 0]);
    assert_eq!(
        decode_hello(&encoded).unwrap(),
        (hello, WireShapes::default())
    );
}

#[test]
fn shape_tables_of_one_and_of_the_maximum_size_round_trip() {
    for count in [1, 4, MAX_WIRE_SHAPES] {
        let shapes = table(count);
        let encoded = encode_hello(sample(), &shapes);
        assert_eq!(encoded.len(), HELLO_LEN + 2 + count * 16);
        assert_eq!(decode_hello(&encoded).unwrap(), (sample(), shapes));
    }
}

#[test]
fn malformed_shape_tables_are_invalid_data() {
    let invalid =
        |bytes: &[u8]| decode_hello(bytes).unwrap_err().kind() == std::io::ErrorKind::InvalidData;

    let mut oversize = encode_hello(sample(), &WireShapes::default());
    oversize.truncate(HELLO_LEN);
    oversize.extend_from_slice(&((MAX_WIRE_SHAPES + 1) as u16).to_le_bytes());
    oversize.resize(HELLO_LEN + 2 + (MAX_WIRE_SHAPES + 1) * 16, 0);
    assert!(invalid(&oversize));

    let two = encode_hello(sample(), &table(2));
    let mut swapped = two.clone();
    let (first, second) = (HELLO_LEN + 2, HELLO_LEN + 2 + 16);
    swapped[first..first + 8].copy_from_slice(&2_000u64.to_le_bytes());
    swapped[second..second + 8].copy_from_slice(&1_500u64.to_le_bytes());
    assert!(invalid(&swapped), "descending ids");

    let mut duplicate = two.clone();
    duplicate[second..second + 8].copy_from_slice(&1_000u64.to_le_bytes());
    assert!(invalid(&duplicate), "duplicate ids");

    assert!(invalid(&two[..two.len() - 1]), "truncated trailer");
    assert!(invalid(&two[..HELLO_LEN + 1]), "missing count");
    let mut trailing = two.clone();
    trailing.push(0);
    assert!(invalid(&trailing), "trailing bytes");
}

#[test]
fn hello_rejects_unknown_capability_bits_and_old_versions() {
    let hello = sample();
    let mut unknown = encode_hello(hello, &WireShapes::default());
    unknown[6] = 1;
    assert_eq!(
        decode_hello(&unknown).unwrap_err().kind(),
        std::io::ErrorKind::InvalidData
    );

    let mut old = encode_hello(hello, &WireShapes::default());
    old[4] = 6;
    let old_error = decode_hello(&old).unwrap_err();
    assert_eq!(old_error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(hello_version_mismatch(&old_error), Some(6));
    assert_eq!(
        hello_version_mismatch(&decode_hello(&unknown).unwrap_err()),
        None
    );

    let mut unknown_gates = encode_hello(hello, &WireShapes::default());
    unknown_gates[32] = 4;
    assert_eq!(
        decode_hello(&unknown_gates).unwrap_err().kind(),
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
