use super::replica::{Replica, Update, REQUEST_RETRY};
use super::send::snapshot_frames;
use super::table::{Changes, Table};
use crate::fabric::{NodeId, Uid, MAX_PAYLOAD};
use crate::presence::tracking::{
    PresenceChange, PresenceMember, TopicFrame, TopicPresence, Tracked, ENTRIES_BYTE_BUDGET,
};
use crate::presence::types::SyncFrame;
use bytes::Bytes;
use std::time::Instant;

const A: NodeId = NodeId(1);
const B: NodeId = NodeId(2);

fn item(topic: &str, conn: u64, uid: &str, meta: &str) -> Tracked {
    Tracked {
        topic: topic.to_owned(),
        conn,
        uid: Uid::from(uid),
        meta: Bytes::copy_from_slice(meta.as_bytes()),
    }
}

fn member(uid: &str, meta: &str) -> PresenceMember {
    PresenceMember::new(Uid::from(uid), Bytes::copy_from_slice(meta.as_bytes()))
}

fn joined(uid: &str, meta: &str) -> PresenceChange {
    PresenceChange::Joined(member(uid, meta))
}

fn left(uid: &str, meta: &str) -> PresenceChange {
    PresenceChange::Left(member(uid, meta))
}

fn drained(changes: &mut Changes) -> Vec<(String, PresenceChange)> {
    changes
        .drain(..)
        .map(|(topic, change)| (topic.to_string(), change))
        .collect()
}

#[test]
fn a_uid_joins_on_its_first_connection_and_leaves_with_its_last() {
    let mut table = Table::default();
    let mut changes = Changes::new();
    table.upsert(A, 1, item("room", 1, "alice", "1"), &mut changes);
    table.upsert(A, 1, item("room", 2, "alice", "2"), &mut changes);
    table.upsert(B, 7, item("room", 1, "alice", "3"), &mut changes);
    assert_eq!(
        drained(&mut changes),
        vec![("room".to_owned(), joined("alice", "1"))]
    );

    table.remove(A, "room", 1, &mut changes);
    table.drop_node(B, &mut changes);
    assert!(changes.is_empty(), "alice still has a connection on A");
    assert_eq!(
        table.presence("room", 10).members,
        vec![member("alice", "2")]
    );

    table.remove(A, "room", 2, &mut changes);
    assert_eq!(
        drained(&mut changes),
        vec![("room".to_owned(), left("alice", "2"))]
    );
    assert_eq!(table.presence("room", 10), TopicPresence::default());
    assert_eq!(table.owned_len(A), 0);
}

#[test]
fn retracking_a_connection_updates_meta_silently_and_a_new_uid_replaces_the_old_one() {
    let mut table = Table::default();
    let mut changes = Changes::new();
    table.upsert(A, 1, item("room", 1, "alice", "1"), &mut changes);
    table.upsert(
        A,
        1,
        item("room", 1, "alice", r#"{"away":true}"#),
        &mut changes,
    );
    assert_eq!(
        drained(&mut changes),
        vec![("room".to_owned(), joined("alice", "1"))]
    );
    assert_eq!(
        table.presence("room", 1).members[0].meta,
        Bytes::from_static(br#"{"away":true}"#)
    );

    table.upsert(A, 1, item("room", 1, "bob", "null"), &mut changes);
    assert_eq!(
        drained(&mut changes),
        vec![
            ("room".to_owned(), left("alice", r#"{"away":true}"#)),
            ("room".to_owned(), joined("bob", "null"))
        ]
    );
    assert_eq!(table.owned_len(A), 1);
}

#[test]
fn members_are_sorted_by_uid_and_truncated_at_the_limit() {
    let mut table = Table::default();
    let mut changes = Changes::new();
    for (conn, uid) in ["carol", "alice", "bob"].into_iter().enumerate() {
        table.upsert(A, 1, item("room", conn as u64, uid, "null"), &mut changes);
    }
    let presence = table.presence("room", 2);
    let uids: Vec<_> = presence
        .members
        .iter()
        .map(|member| member.uid.clone())
        .collect();
    assert_eq!(uids, vec![Uid::from("alice"), Uid::from("bob")]);
    assert!(presence.truncated);
    assert!(!table.presence("room", 3).truncated);
}

#[test]
fn a_snapshot_replaces_a_process_without_flapping_members_that_stay() {
    let mut table = Table::default();
    let mut changes = Changes::new();
    table.upsert(B, 7, item("room", 1, "alice", "1"), &mut changes);
    table.upsert(B, 7, item("room", 2, "bob", "1"), &mut changes);
    changes.clear();
    table.replace_node(
        B,
        7,
        vec![item("room", 3, "alice", "1"), item("hall", 4, "dana", "1")],
        &mut changes,
    );
    assert_eq!(
        drained(&mut changes),
        vec![
            ("hall".to_owned(), joined("dana", "1")),
            ("room".to_owned(), left("bob", "1"))
        ]
    );
    let mut items = table.owned_items(B);
    items.sort_by_key(|item| item.conn);
    assert_eq!(
        items,
        vec![item("room", 3, "alice", "1"), item("hall", 4, "dana", "1")]
    );

    table.replace_node(B, 8, Vec::new(), &mut changes);
    assert_eq!(
        drained(&mut changes).len(),
        2,
        "a new generation drops everything the old one held"
    );
}

#[test]
fn a_gap_buffers_updates_until_a_snapshot_and_replays_the_newer_ones() {
    let mut table = Table::default();
    let mut changes = Changes::new();
    let mut replica = Replica::new(7);
    replica.update(
        &mut table,
        B,
        Update::Track(1, item("room", 1, "alice", "1")),
        &mut changes,
    );
    replica.update(
        &mut table,
        B,
        Update::Track(1, item("room", 9, "zed", "1")),
        &mut changes,
    );
    assert_eq!(replica.version, 1, "a duplicate is ignored");
    replica.update(
        &mut table,
        B,
        Update::Track(3, item("room", 3, "carol", "1")),
        &mut changes,
    );
    replica.update(
        &mut table,
        B,
        Update::Untrack(4, "room".to_owned(), 1),
        &mut changes,
    );
    assert!(!replica.synced);
    assert_eq!(
        table.owned_len(B),
        1,
        "updates after the gap wait for the snapshot"
    );

    let now = Instant::now();
    assert!(replica.wants_snapshot(now));
    assert!(
        !replica.wants_snapshot(now),
        "a second request waits for the retry interval"
    );
    assert!(replica.wants_snapshot(now + REQUEST_RETRY));

    replica.begin(2, 2);
    replica.entries(2, vec![item("room", 1, "alice", "1")]);
    replica.entries(2, vec![item("room", 2, "bob", "1")]);
    replica.end(&mut table, B, 2, 2, &mut changes);
    assert!(replica.synced);
    assert_eq!(replica.version, 4);
    let uids: Vec<_> = table
        .presence("room", 10)
        .members
        .into_iter()
        .map(|member| member.uid)
        .collect();
    assert_eq!(uids, vec![Uid::from("bob"), Uid::from("carol")]);
}

#[test]
fn an_incomplete_snapshot_or_a_newer_digest_leaves_the_replica_unsynced() {
    let mut table = Table::default();
    let mut changes = Changes::new();
    let mut replica = Replica::new(7);
    replica.digest(0);
    assert!(
        replica.synced,
        "a process that never tracked anything has nothing to send"
    );
    replica.digest(5);
    assert!(!replica.synced);

    replica.begin(5, 2);
    replica.entries(5, vec![item("room", 1, "alice", "1")]);
    replica.end(&mut table, B, 5, 2, &mut changes);
    assert!(!replica.synced, "one entry is missing");
    replica.begin(5, 1);
    replica.entries(4, vec![item("room", 1, "alice", "1")]);
    replica.end(&mut table, B, 5, 1, &mut changes);
    assert!(
        !replica.synced,
        "entries of another snapshot are not mixed in"
    );
    assert_eq!(table.owned_len(B), 0);
}

#[test]
fn snapshot_frames_stay_within_one_fabric_frame() {
    let meta = format!("\"{}\"", "x".repeat(400));
    let items: Vec<_> = (0..200)
        .map(|conn| item("presence.room", conn, "a-long-enough-uid", &meta))
        .collect();
    let frames = snapshot_frames(1, 1, 9, &items);
    assert!(
        frames.len() > 3,
        "200 items of about 470 bytes need more than one entries frame"
    );
    assert!(matches!(
        frames.first(),
        Some(TopicFrame::Begin { count: 200, .. })
    ));
    assert!(matches!(
        frames.last(),
        Some(TopicFrame::End { count: 200, .. })
    ));
    let mut total = 0;
    for frame in frames {
        if let TopicFrame::Entries { items, .. } = &frame {
            total += items.len();
        }
        let encoded = postcard::to_allocvec(&SyncFrame::Topic(frame)).unwrap();
        assert!(encoded.len() <= ENTRIES_BYTE_BUDGET + 64 && encoded.len() < MAX_PAYLOAD);
    }
    assert_eq!(total, 200);
    assert_eq!(snapshot_frames(1, 1, 0, &[]).len(), 2);
}
