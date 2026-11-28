mod coverage;
mod guard;
pub mod history;
mod inbox;
mod relay;
#[cfg(test)]
mod tests;

use super::cluster::Cluster;
use crate::rooms_cluster::client::Client;
use crate::support::{evidence::Evidence, jwt::Signer};
use anyhow::Result;

pub const SUBJECT: &str = "91001001";

pub struct Notices {
    probe: guard::Guard,
}

impl Notices {
    pub fn new(signer: &Signer, head: &str) -> Result<Self> {
        Ok(Self {
            probe: guard::Guard::new(signer, head)?,
        })
    }

    pub fn prepare(&mut self, client: &Client, cluster: &Cluster) -> Result<()> {
        self.probe.prepare(client, cluster)
    }

    pub fn check(&mut self, client: &Client, cluster: &Cluster, phase: &str) -> Result<()> {
        self.probe.check(client, cluster, phase)
    }

    pub fn evidence(&self) -> Evidence {
        self.probe.evidence()
    }
}
