use super::super::cluster::Cluster;
use crate::rooms_cluster::client::Client;
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Rows = BTreeMap<String, Value>;

pub fn available(client: &Client, port: u16, subject: &str) -> Result<bool> {
    let response = client.request(port, "GET", &format!("/notify/{subject}"), None)?;
    if matches!(response.status, 404 | 405) {
        return Ok(false);
    }
    ensure!(
        response.status == 200,
        "inbox probe on {port} returned {}",
        response.status
    );
    append(&mut Rows::new(), &serde_json::from_slice(&response.body)?)?;
    Ok(true)
}

pub fn read(client: &Client, port: u16, subject: &str) -> Result<Rows> {
    let mut path = format!("/notify/{subject}");
    let mut rows = Rows::new();
    let mut pages = BTreeSet::new();
    loop {
        ensure!(
            pages.insert(path.clone()),
            "notify inbox repeated its cursor"
        );
        let response = client.request(port, "GET", &path, None)?;
        ensure!(
            response.status == 200,
            "notify inbox on {port} returned {}",
            response.status
        );
        let page: Value = serde_json::from_slice(&response.body)?;
        append(&mut rows, &page)?;
        match page["links"]["next"].as_str() {
            Some(next) => path = next.to_owned(),
            None => return Ok(rows),
        }
    }
}

pub fn append(rows: &mut Rows, page: &Value) -> Result<()> {
    for row in page["data"]
        .as_array()
        .context("notify inbox has no data array")?
    {
        let id = row["id"].as_str().context("notification id missing")?;
        let body = row.get("body").context("notification body missing")?;
        ensure!(body.is_object(), "notification body is not an object");
        ensure!(
            rows.insert(id.to_owned(), body.clone()).is_none(),
            "duplicate inbox notification {id}"
        );
    }
    Ok(())
}

pub fn convert(cluster: &Cluster, image: &str) -> Result<u64> {
    let mut total = 0;
    loop {
        let output = cluster.once(
            image,
            &["notify", "recipient", "update", "--guard", "user", "--json"],
        )?;
        let value: Value =
            serde_json::from_slice(&output.stdout).context("notify recipient update JSON")?;
        let updated = value["updated"]
            .as_u64()
            .context("recipient update lacks updated")?;
        total += updated;
        let more = value["more"]
            .as_bool()
            .context("recipient update lacks more")?;
        if !more {
            return Ok(total);
        }
        ensure!(updated > 0, "notify recipient update made no progress");
    }
}
