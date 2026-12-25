use super::super::{
    OBSERVE_WITHIN,
    cluster::{Cluster, NODES, Node},
};
use super::{
    SUBJECT,
    coverage::{Coverage, History, Version},
    inbox, relay,
};
use crate::protocol::ws_client::WsClient;
use crate::rooms_cluster::client::Client;
use crate::support::{evidence::Evidence, jwt::Signer};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

pub(super) struct Receiver {
    pub subject: String,
    pub token: String,
    pub stored: inbox::Rows,
}

impl Receiver {
    pub fn new(signer: &Signer, index: usize) -> Result<Self> {
        let subject = format!("{SUBJECT}{index}");
        Ok(Self {
            token: signer.user(&subject)?,
            subject,
            stored: inbox::Rows::new(),
        })
    }

    /// 只有写入收件箱的发送端才会让这一行出现在 HEAD 的收件箱里：HEAD 本身与带收件箱路由的基线 revision；更早的 push-only 基线不落库。
    pub fn record(&mut self, persisted: bool, id: &str, body: &Value) {
        if persisted {
            self.stored.insert(id.to_owned(), body.clone());
        }
    }
}

pub struct Guard {
    receivers: Vec<Receiver>,
    head: String,
    sent: BTreeSet<String>,
    inboxes: BTreeMap<String, bool>,
    history: History,
}

impl Guard {
    pub fn new(signer: &Signer, head: &str) -> Result<Self> {
        Ok(Self {
            receivers: (0..NODES)
                .map(|index| Receiver::new(signer, index))
                .collect::<Result<_>>()?,
            head: head.to_owned(),
            sent: BTreeSet::new(),
            inboxes: BTreeMap::new(),
            history: History::default(),
        })
    }

    pub fn prepare(&mut self, client: &Client, cluster: &Cluster) -> Result<()> {
        self.probe_inboxes(client, cluster)
    }

    fn probe_inboxes(&mut self, client: &Client, cluster: &Cluster) -> Result<()> {
        for node in cluster.serving() {
            if !self.inboxes.contains_key(&node.image) {
                let available =
                    inbox::available(client, node.http, &self.receivers[node.index].subject)?;
                ensure!(
                    node.image != self.head || available,
                    "HEAD is missing its notification inbox route"
                );
                println!(
                    "upgrade-mix notify node {}: inbox={available}; POST and bound WebSocket delivery are checked independently",
                    node.index
                );
                self.inboxes.insert(node.image.clone(), available);
            }
        }
        Ok(())
    }

    pub fn evidence(&self) -> Evidence {
        self.history.evidence()
    }

    pub fn check(&mut self, client: &Client, cluster: &Cluster, phase: &str) -> Result<()> {
        let deadline = Instant::now() + OBSERVE_WITHIN;
        self.probe_inboxes(client, cluster)?;
        let nodes: Vec<&Node> = cluster.serving().collect();
        ensure!(!nodes.is_empty(), "no notification receivers");
        let versions: Vec<Version> = nodes
            .iter()
            .map(|node| Version::of(&node.image, &self.head))
            .collect();
        let mut coverage = Coverage::new(versions.iter().copied());
        relay::drained(cluster, &self.head, deadline)?;
        let mut senders = BTreeSet::new();
        let mut receivers = BTreeSet::new();
        let mut turn = 0;
        loop {
            ensure!(
                Instant::now() < deadline,
                "{phase}: notification relay coverage incomplete within {OBSERVE_WITHIN:?}: {coverage:?}"
            );
            let sender = nodes[(turn / nodes.len()) % nodes.len()];
            let target = nodes[turn % nodes.len()];
            let receiver = &mut self.receivers[target.index];
            let receiver_version = Version::of(&target.image, &self.head);
            let mut socket = connect(target.http, &receiver.token, deadline)?;
            let before = relay::snapshot(client, cluster)?;
            let body = json!({"text": format!("{phase}-node-{}-receiver-{}-notice-{}", sender.index, target.index, self.sent.len())});
            let response = client.request(
                sender.http,
                "POST",
                &format!("/notify/{}", receiver.subject),
                Some(&serde_json::to_vec(&body)?),
            )?;
            ensure!(
                response.status == 200,
                "historical notification POST on node {} returned {}; this revision does not prove the notification delivery contract",
                sender.index,
                response.status
            );
            let id = String::from_utf8(response.body)?
                .trim()
                .trim_matches('"')
                .to_owned();
            ensure!(
                !id.is_empty() && self.sent.insert(id.clone()),
                "notification id empty or reused: {id}"
            );
            receive(&mut socket, &id, &body, deadline).with_context(|| {
                format!(
                    "notify {id} receiver node {} {receiver_version:?}",
                    target.index
                )
            })?;
            socket.close_normally()?;
            let relays = relay::await_delivery(client, cluster, &before, deadline)?;
            relay::drained(cluster, &self.head, deadline)?;
            let after = relay::snapshot(client, cluster)?;
            let settled_relays = relay::increments(&before, &after)?;
            ensure!(
                relays.iter().all(|node| settled_relays.contains(node)),
                "relay delivery counters changed after drain"
            );
            let relay_versions: Vec<Version> = settled_relays
                .iter()
                .map(|&index| Version::of(&cluster.nodes[index].image, &self.head))
                .collect();
            coverage.record(
                Version::of(&sender.image, &self.head),
                &relay_versions,
                receiver_version,
            );
            let persisted = sender.image == self.head
                || self.inboxes.get(&sender.image).copied().unwrap_or(false);
            receiver.record(persisted, &id, &body);
            for node in nodes.iter().filter(|node| node.image == self.head) {
                for receiver in &self.receivers {
                    let read = inbox::read(client, node.http, &receiver.subject)?;
                    ensure!(
                        read == receiver.stored,
                        "HEAD inbox id/body set differs on node {} for subject {} after {id}: read {read:?}, expected {:?}",
                        node.index,
                        receiver.subject,
                        receiver.stored
                    );
                }
            }
            println!(
                "upgrade-mix {phase}: notify id={id}, name=full_backend.notice, body={body}, POST=node {} {:?}, relay nodes={settled_relays:?} versions={relay_versions:?}, delivered counters={before:?}->{after:?}, receiver=node {} {receiver_version:?} subject={}, pending=0 dead_letters=0",
                sender.index,
                Version::of(&sender.image, &self.head),
                target.index,
                self.receivers[target.index].subject
            );
            senders.insert(sender.index);
            receivers.insert(target.index);
            turn += 1;
            ensure!(
                Instant::now() < deadline,
                "{phase}: notification evidence exceeded {OBSERVE_WITHIN:?}"
            );
            if coverage.complete() && senders.len() == nodes.len() && receivers.len() == nodes.len()
            {
                break;
            }
        }
        if !coverage.mixed() && versions[0] == Version::Head {
            remaining(deadline)?;
            ensure!(
                inbox::convert(cluster, &self.head)? == 0,
                "guard history unexpectedly required bare-subject recipient conversion"
            );
            remaining(deadline)?;
            ensure!(
                inbox::convert(cluster, &self.head)? == 0,
                "guard recipient conversion rerun was not zero"
            );
            println!("upgrade-mix {phase}: guard recipient conversion updated=0, rerun=0");
        }
        remaining(deadline)?;
        self.history.record(&coverage)?;
        println!(
            "upgrade-mix {phase}: guard notification relay-to-receiver pairs={:?}, database ids={}, sender nodes={senders:?}, receiver nodes={receivers:?}",
            coverage.pairs(),
            self.receivers
                .iter()
                .map(|receiver| receiver.stored.len())
                .sum::<usize>()
        );
        Ok(())
    }
}

fn remaining(deadline: Instant) -> Result<std::time::Duration> {
    let left = deadline.saturating_duration_since(Instant::now());
    ensure!(!left.is_zero(), "notification observation deadline expired");
    Ok(left)
}

pub(super) fn connect(port: u16, token: &str, deadline: Instant) -> Result<WsClient> {
    let mut socket = WsClient::connect_with_bearer(
        "127.0.0.1",
        port,
        "127.0.0.1",
        "/ws",
        Some(token),
        remaining(deadline)?,
    )?;
    socket.set_read_timeout(remaining(deadline)?)?;
    ensure!(
        socket.recv()?.bytes() == b"bound to uid and joined lobby",
        "WebSocket on {port} did not confirm identity binding"
    );
    Ok(socket)
}

pub(super) fn receive(
    socket: &mut WsClient,
    id: &str,
    body: &Value,
    deadline: Instant,
) -> Result<()> {
    loop {
        socket.set_read_timeout(remaining(deadline)?)?;
        let frame: Value = serde_json::from_slice(socket.recv()?.bytes())?;
        if frame["kind"] != "kxed.notification" {
            continue;
        }
        let notice = &frame["body"];
        if notice["id"] != id {
            continue;
        }
        ensure!(
            notice["name"] == "full_backend.notice" && notice["body"] == *body,
            "notification {id} name or complete body differs: {notice}"
        );
        return Ok(());
    }
}
