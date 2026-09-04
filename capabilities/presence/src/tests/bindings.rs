#[tokio::test]
async fn evict_only_matching_node() {
    let f = FabricHandle::local_only(CountingHandler::new()).await;
    let uid = Uid(Bytes::from_static(b"u1"));
    f.presence().put(uid.clone(), NodeId(1), 10).unwrap();
    assert!(!f.presence().evict(&uid, NodeId(2), 99));
    assert!(!f.presence().owners(&uid).is_empty());
    assert!(f.presence().evict(&uid, NodeId(1), 10));
    assert!(f.presence().owners(&uid).is_empty());
}

#[tokio::test]
async fn repeated_bind_replaces_sender_and_unbinds_cleanly() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
    let uid = Uid(Bytes::from_static(b"repeat"));
    let id = presence.conns.alloc();
    let (first_tx, mut first_rx) = mpsc::channel(1);
    presence
        .bind_user(uid.clone(), id, first_tx)
        .expect("first bind");
    let (second_tx, mut second_rx) = mpsc::channel(1);
    presence
        .bind_user(uid.clone(), id, second_tx)
        .expect("second bind");

    let frame = ClientFrame::Bytes(Bytes::from_static(&[7]));
    presence
        .deliver_local(&uid, frame.clone())
        .expect("deliver");
    assert!(first_rx.try_recv().is_err());
    assert_eq!(second_rx.try_recv().unwrap(), frame);

    presence.unbind_user(&uid, id).expect("unbind");
    assert_eq!(presence.conns.uid_count(), 0);
    assert!(fabric.presence().owners(&uid).is_empty());
}
#[tokio::test]
async fn newer_local_bind_replaces_remote_route_without_restoring_it_on_unbind() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
    let uid = Uid(Bytes::from_static(b"single-owner"));
    let remote = NodeId(fabric.local_id().0.wrapping_add(1));
    fabric.presence().put(uid.clone(), remote, 7).unwrap();

    let id = presence.conns.alloc();
    let (sender, _receiver) = mpsc::channel(1);
    presence
        .bind_user(uid.clone(), id, sender)
        .expect("local bind");
    assert_eq!(fabric.presence().get(&uid).unwrap().node, fabric.local_id());
    presence.unbind_user(&uid, id).expect("local unbind");

    assert!(fabric.presence().get(&uid).is_none());
}
#[tokio::test]
async fn uid_admission_guarantees_every_presence_control_frame_fits() {
    let fabric = FabricHandle::local_only(CountingHandler::new()).await;
    let presence = PresenceRuntime::new(fabric.clone());
    let rejected = Uid(Bytes::from(vec![0; MAX_UID_BYTES + 1]));
    let (rejected_tx, _rejected_rx) = mpsc::channel(1);
    assert_eq!(
        presence.bind_user(rejected.clone(), presence.conns.alloc(), rejected_tx),
        Err(Reject::TooLarge)
    );
    assert_eq!(presence.conns.uid_count(), 0);
    assert!(fabric.presence().owners(&rejected).is_empty());

    let accepted = Uid(Bytes::from(vec![0xff; MAX_UID_BYTES]));
    let connection = presence.conns.alloc();
    let (accepted_tx, _accepted_rx) = mpsc::channel(1);
    presence
        .bind_user(accepted.clone(), connection, accepted_tx)
        .expect("maximum admitted uid");
    presence
        .unbind_user(&accepted, connection)
        .expect("maximum admitted uid eviction");

    for payload in [
        postcard::to_allocvec(&Put {
            uid: accepted.clone(),
            node: u128::MAX,
            generation: u64::MAX,
            seq: u64::MAX,
        })
        .unwrap(),
        postcard::to_allocvec(&Evict {
            uid: accepted.clone(),
            node: u128::MAX,
            generation: u64::MAX,
            seq: u64::MAX,
        })
        .unwrap(),
    ] {
        assert!(payload.len() + PRESENCE_TOPIC.len() <= MAX_PAYLOAD);
    }
    let sync = postcard::to_allocvec(&SyncFrame::Entry {
        node: u128::MAX,
        generation: u64::MAX,
        revision: u64::MAX,
        uid: accepted,
        seq: u64::MAX,
    })
    .unwrap();
    assert!(sync.len() + 16 <= MAX_PAYLOAD);

    presence.shutdown().await.unwrap();
    fabric.shutdown().await;
}
use super::*;
