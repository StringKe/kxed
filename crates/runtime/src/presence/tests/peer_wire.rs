use super::*;
use crate::presence::runtime::{decode_evict, decode_put, decode_sync};
use crate::presence::MAX_UID_BYTES;

fn put(uid: Uid) -> Put {
    Put {
        uid,
        node: 7,
        generation: 1,
        seq: 2,
    }
}

fn wire(value: &impl serde::Serialize) -> Vec<u8> {
    postcard::to_allocvec(value).expect("frame encodes")
}

fn trailing(mut bytes: Vec<u8>) -> Bytes {
    bytes.push(0);
    Bytes::from(bytes)
}

#[test]
fn peer_frames_with_trailing_bytes_are_rejected() {
    let put = put(Uid::from("alice"));
    let evict = Evict {
        uid: put.uid.clone(),
        node: 7,
        generation: 1,
        seq: 3,
    };
    let sync = SyncFrame::Entry {
        node: 7,
        generation: 1,
        revision: 4,
        uid: put.uid.clone(),
        seq: 2,
    };
    assert_eq!(decode_put(&Bytes::from(wire(&put))), Some(put.clone()));
    assert_eq!(
        decode_evict(&Bytes::from(wire(&evict))),
        Some(evict.clone())
    );
    assert_eq!(decode_sync(&Bytes::from(wire(&sync))), Some(sync.clone()));
    assert_eq!(decode_put(&trailing(wire(&put))), None);
    assert_eq!(decode_evict(&trailing(wire(&evict))), None);
    assert_eq!(decode_sync(&trailing(wire(&sync))), None);
}

#[test]
fn remote_uids_obey_the_local_uid_limit() {
    let at_limit = put(Uid(Bytes::from(vec![0xff; MAX_UID_BYTES])));
    assert_eq!(decode_put(&Bytes::from(wire(&at_limit))), Some(at_limit));
    let over = put(Uid(Bytes::from(vec![0xff; MAX_UID_BYTES + 1])));
    assert_eq!(decode_put(&Bytes::from(wire(&over))), None);
}
