use crate::fabric::{NodeId, Uid};
use crate::presence::tracking::{PresenceChange, PresenceMember, TopicPresence, Tracked};
use bytes::Bytes;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

/// (node, generation, conn)：同一 uid 的多条连接按它排序，成员的 meta 取最小的一条，各进程得出同一个结论。
type RefKey = (u128, u64, u64);
type Refs = BTreeMap<RefKey, Bytes>;
pub(crate) type Changes = Vec<(Arc<str>, PresenceChange)>;

/// 本机与各远端进程被跟踪条目的并集。uid 的连接引用从无到有记 `Joined`，从有到无记 `Left`。
#[derive(Default)]
pub(crate) struct Table {
    topics: HashMap<Arc<str>, HashMap<Uid, Refs>>,
    owned: HashMap<NodeId, Owned>,
}

struct Owned {
    generation: u64,
    entries: HashMap<(Arc<str>, u64), Uid>,
}

impl Table {
    pub(crate) fn owned_len(&self, node: NodeId) -> usize {
        self.owned.get(&node).map_or(0, |owned| owned.entries.len())
    }

    pub(crate) fn holds(&self, node: NodeId, topic: &str, conn: u64) -> bool {
        let Some(topic) = self.interned(topic) else {
            return false;
        };
        self.owned
            .get(&node)
            .is_some_and(|owned| owned.entries.contains_key(&(topic, conn)))
    }

    /// 同一 (topic, conn) 再次跟踪时更新 meta 或换 uid；只换 meta 不产生变化。
    pub(crate) fn upsert(
        &mut self,
        node: NodeId,
        generation: u64,
        item: Tracked,
        changes: &mut Changes,
    ) {
        let Tracked {
            topic,
            conn,
            uid,
            meta,
        } = item;
        let topic = self.interned(&topic).unwrap_or_else(|| Arc::from(topic));
        let owned = self.owned.entry(node).or_insert_with(|| Owned {
            generation,
            entries: HashMap::new(),
        });
        let previous = owned.entries.insert((topic.clone(), conn), uid.clone());
        let key = (node.0, owned.generation, conn);
        if let Some(previous) = previous.filter(|previous| *previous != uid) {
            detach(&mut self.topics, &topic, &previous, key, changes);
        }
        let refs = self
            .topics
            .entry(topic.clone())
            .or_default()
            .entry(uid.clone())
            .or_default();
        let first = refs.is_empty();
        refs.insert(key, meta);
        if first {
            let meta = refs.values().next().cloned().unwrap_or_default();
            changes.push((
                topic,
                PresenceChange::Joined(PresenceMember::new(uid, meta)),
            ));
        }
    }

    pub(crate) fn remove(&mut self, node: NodeId, topic: &str, conn: u64, changes: &mut Changes) {
        let Some(topic) = self.interned(topic) else {
            return;
        };
        let Some(owned) = self.owned.get_mut(&node) else {
            return;
        };
        let Some(uid) = owned.entries.remove(&(topic.clone(), conn)) else {
            return;
        };
        let key = (node.0, owned.generation, conn);
        if owned.entries.is_empty() {
            self.owned.remove(&node);
        }
        detach(&mut self.topics, &topic, &uid, key, changes);
    }

    /// 进程离开 membership 或换代时整体摘掉它名下的条目。
    pub(crate) fn drop_node(&mut self, node: NodeId, changes: &mut Changes) {
        let Some(owned) = self.owned.remove(&node) else {
            return;
        };
        let generation = owned.generation;
        for ((topic, conn), uid) in owned.entries {
            detach(
                &mut self.topics,
                &topic,
                &uid,
                (node.0, generation, conn),
                changes,
            );
        }
    }

    /// 用快照替换某进程名下的条目：先写入新条目再摘掉多余的，仍在线的 uid 不会先离开再加入。
    pub(crate) fn replace_node(
        &mut self,
        node: NodeId,
        generation: u64,
        items: Vec<Tracked>,
        changes: &mut Changes,
    ) {
        if self
            .owned
            .get(&node)
            .is_some_and(|owned| owned.generation != generation)
        {
            self.drop_node(node, changes);
        }
        let stale: Vec<(Arc<str>, u64)> = {
            let incoming: HashSet<(&str, u64)> = items
                .iter()
                .map(|item| (item.topic.as_str(), item.conn))
                .collect();
            self.owned
                .get(&node)
                .map(|owned| {
                    owned
                        .entries
                        .keys()
                        .filter(|(topic, conn)| !incoming.contains(&(&**topic, *conn)))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default()
        };
        for item in items {
            self.upsert(node, generation, item, changes);
        }
        for (topic, conn) in stale {
            self.remove(node, &topic, conn, changes);
        }
    }

    /// 某进程名下的全部条目，用于向对端发送快照。
    pub(crate) fn owned_items(&self, node: NodeId) -> Vec<Tracked> {
        let Some(owned) = self.owned.get(&node) else {
            return Vec::new();
        };
        owned
            .entries
            .iter()
            .filter_map(|((topic, conn), uid)| {
                let meta =
                    self.topics
                        .get(&**topic)?
                        .get(uid)?
                        .get(&(node.0, owned.generation, *conn))?;
                Some(Tracked {
                    topic: topic.to_string(),
                    conn: *conn,
                    uid: uid.clone(),
                    meta: meta.clone(),
                })
            })
            .collect()
    }

    pub(crate) fn has_presence(&self, topic: &str) -> bool {
        self.topics
            .get(topic)
            .is_some_and(|members| !members.is_empty())
    }

    pub(crate) fn presence_count(&self, topic: &str) -> usize {
        self.topics.get(topic).map_or(0, HashMap::len)
    }

    pub(crate) fn presence(&self, topic: &str, limit: usize) -> TopicPresence {
        let Some(members) = self.topics.get(topic) else {
            return TopicPresence::default();
        };
        let mut list: Vec<PresenceMember> = members
            .iter()
            .filter_map(|(uid, refs)| {
                Some(PresenceMember::new(
                    uid.clone(),
                    refs.values().next()?.clone(),
                ))
            })
            .collect();
        let by_uid = |left: &PresenceMember, right: &PresenceMember| left.uid.0.cmp(&right.uid.0);
        let truncated = list.len() > limit;
        if truncated {
            list.select_nth_unstable_by(limit, by_uid);
            list.truncate(limit);
        }
        list.sort_unstable_by(by_uid);
        TopicPresence {
            members: list,
            truncated,
        }
    }

    fn interned(&self, topic: &str) -> Option<Arc<str>> {
        self.topics.get_key_value(topic).map(|(key, _)| key.clone())
    }
}

fn detach(
    topics: &mut HashMap<Arc<str>, HashMap<Uid, Refs>>,
    topic: &Arc<str>,
    uid: &Uid,
    key: RefKey,
    changes: &mut Changes,
) {
    let Some(members) = topics.get_mut(&**topic) else {
        return;
    };
    let Some(refs) = members.get_mut(uid) else {
        return;
    };
    let Some(meta) = refs.remove(&key) else {
        return;
    };
    if refs.is_empty() {
        members.remove(uid);
        changes.push((
            topic.clone(),
            PresenceChange::Left(PresenceMember::new(uid.clone(), meta)),
        ));
    }
    if members.is_empty() {
        topics.remove(&**topic);
    }
}
