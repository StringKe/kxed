use crate::support::evidence::Evidence;
use anyhow::{ensure, Result};
use std::collections::BTreeSet;

#[derive(Default)]
pub struct History {
    base: bool,
    head: bool,
    mixed: usize,
}

impl History {
    pub fn record(&mut self, coverage: &Coverage) -> Result<()> {
        ensure!(
            coverage.complete(),
            "notification stable state has incomplete relay/receiver coverage: {coverage:?}"
        );
        if coverage.mixed() {
            self.mixed += 1;
        } else if coverage.versions.contains(&Version::Old) {
            self.base = true;
        } else {
            self.head = true;
        }
        Ok(())
    }

    pub fn evidence(&self) -> Evidence {
        if self.base && self.head && self.mixed > 0 {
            Evidence::Pass
        } else {
            Evidence::Unknown(format!(
                "guard notification delivery coverage incomplete: base={}, HEAD={}, mixed stable states={}; each mixed state must prove all four relay-to-receiver version pairs",
                self.base, self.head, self.mixed
            ))
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Version {
    Old,
    Head,
}

impl Version {
    pub fn of(image: &str, head: &str) -> Self {
        if image == head {
            Self::Head
        } else {
            Self::Old
        }
    }
}

#[derive(Debug)]
pub struct Coverage {
    versions: BTreeSet<Version>,
    posts: BTreeSet<Version>,
    pairs: BTreeSet<(Version, Version)>,
}

impl Coverage {
    pub fn new(versions: impl IntoIterator<Item = Version>) -> Self {
        Self {
            versions: versions.into_iter().collect(),
            posts: BTreeSet::new(),
            pairs: BTreeSet::new(),
        }
    }

    pub fn record(&mut self, post: Version, relays: &[Version], receiver: Version) {
        self.posts.insert(post);
        for relay in relays {
            self.pairs.insert((*relay, receiver));
        }
    }

    pub fn complete(&self) -> bool {
        !self.versions.is_empty()
            && self.versions.iter().all(|from| {
                self.posts.contains(from)
                    && self
                        .versions
                        .iter()
                        .all(|to| self.pairs.contains(&(*from, *to)))
            })
    }

    pub fn mixed(&self) -> bool {
        self.versions.len() == 2
    }

    pub fn pairs(&self) -> &BTreeSet<(Version, Version)> {
        &self.pairs
    }
}
