use crate::rooms_cluster::client::Client;
use crate::upgrade_mix::cluster::Cluster;
use crate::upgrade_mix::notify::inbox;
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use std::collections::BTreeMap;

pub const SUBJECTS: [&str; 3] = ["91003000", "91003001", "91003002"];

/// 本场景里服务端确认写入的每条通知：id 对 (subject, 正文)，之后与各 revision 读到的收件箱逐条比对。
#[derive(Default)]
pub struct Sent {
    pub rows: BTreeMap<String, (String, Value)>,
}

impl Sent {
    pub fn send(
        &mut self,
        client: &Client,
        port: u16,
        subject: &str,
        text: &str,
    ) -> Result<String> {
        let (id, body) = post(client, port, subject, text)?;
        self.record(id.clone(), subject, body)?;
        Ok(id)
    }

    pub fn record(&mut self, id: String, subject: &str, body: Value) -> Result<()> {
        ensure!(
            !id.is_empty()
                && self
                    .rows
                    .insert(id.clone(), (subject.to_owned(), body))
                    .is_none(),
            "notification id empty or reused: {id}"
        );
        Ok(())
    }

    pub fn of(&self, subject: &str) -> inbox::Rows {
        self.rows
            .iter()
            .filter(|(_, (to, _))| to == subject)
            .map(|(id, (_, body))| (id.clone(), body.clone()))
            .collect()
    }

    /// 某个 revision 的收件箱路由读到的全部行必须正好是已确认写入的行，不多不少、正文一致。
    pub fn expect_inbox(
        &self,
        client: &Client,
        port: u16,
        ids: Option<&[String]>,
    ) -> Result<usize> {
        let mut seen = 0;
        for subject in SUBJECTS {
            let mut expected = self.of(subject);
            if let Some(ids) = ids {
                expected.retain(|id, _| ids.contains(id));
            }
            let read = inbox::read(client, port, subject)?;
            ensure!(
                read == expected,
                "inbox of {subject} on {port} differs: read {} rows, expected {}",
                read.len(),
                expected.len()
            );
            seen += read.len();
        }
        Ok(seen)
    }
}

/// 服务端确认写入的通知 id 与正文；还没有记进账本，多线程发送时由调用方汇总。
pub fn post(client: &Client, port: u16, subject: &str, text: &str) -> Result<(String, Value)> {
    let body = json!({ "text": text });
    let response = client.request(
        port,
        "POST",
        &format!("/notify/{subject}"),
        Some(&serde_json::to_vec(&body)?),
    )?;
    ensure!(
        response.status == 200,
        "POST /notify/{subject} on {port} returned {}",
        response.status
    );
    let id = String::from_utf8(response.body)?
        .trim()
        .trim_matches('"')
        .to_owned();
    Ok((id, body))
}

fn rows_of(value: &Value) -> Result<&Vec<Value>> {
    value
        .as_array()
        .or_else(|| value["items"].as_array())
        .with_context(|| format!("command output has no rows: {value}"))
}

fn json_command(cluster: &Cluster, image: &str, args: &[&str]) -> Result<Value> {
    let output = cluster.once(image, args)?;
    serde_json::from_slice(&output.stdout).with_context(|| format!("{args:?} did not print JSON"))
}

/// push 通道的 (待投递, 死信) 行数，数据库里的真实计数。
pub fn backlog(cluster: &Cluster, image: &str) -> Result<(u64, u64)> {
    let status = json_command(cluster, image, &["notify", "status", "--json"])?;
    let push = rows_of(&status)?
        .iter()
        .find(|row| row["channel"] == "push")
        .context("notify status lacks the push channel")?;
    Ok((
        push["pending"].as_u64().context("pending")?,
        push["dead_letters"].as_u64().context("dead_letters")?,
    ))
}

pub fn dead_letters(cluster: &Cluster, image: &str) -> Result<Vec<Value>> {
    let list = json_command(
        cluster,
        image,
        &["notify", "dead", "list", "--limit", "256", "--json"],
    )?;
    Ok(rows_of(&list)?.clone())
}
