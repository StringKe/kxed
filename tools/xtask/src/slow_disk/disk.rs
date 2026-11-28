//! 被冻结的 Task 存储：本机 SQLite 文件所在的 loop 卷，或数据源专用容器的数据卷。

use super::server::{self, ServerDisk};
use super::volume::{self, Volume};
use anyhow::Result;
use std::time::Duration;

pub enum Disk {
    Local(Volume),
    Server(ServerDisk),
}

impl Disk {
    pub fn create(name: &str) -> Result<Self> {
        match name {
            "sqlite" => Ok(Self::Local(Volume::create()?)),
            server => Ok(Self::Server(ServerDisk::create(server)?)),
        }
    }

    pub fn storage_url(&self) -> String {
        match self {
            Self::Local(volume) => format!(
                "sqlite://{}?mode=rwc",
                volume.dir().join("tasks.sqlite").display()
            ),
            Self::Server(disk) => disk.storage_url(),
        }
    }

    pub fn recovery(&self) -> Duration {
        match self {
            Self::Local(_) => Duration::from_secs(30),
            Self::Server(disk) => disk.recovery(),
        }
    }

    pub fn server_log(&self) -> Option<String> {
        match self {
            Self::Local(_) => None,
            Self::Server(disk) => Some(disk.server_log()),
        }
    }

    pub fn freeze(&self) -> Result<Frozen<'_>> {
        match self {
            Self::Local(volume) => Ok(Frozen::Local(volume.freeze()?)),
            Self::Server(disk) => Ok(Frozen::Server(disk.freeze()?)),
        }
    }
}

pub enum Frozen<'a> {
    Local(volume::Freeze<'a>),
    Server(server::Frozen<'a>),
}

impl Frozen<'_> {
    pub fn thaw(self) -> Result<()> {
        match self {
            Self::Local(freeze) => freeze.thaw(),
            Self::Server(freeze) => freeze.thaw(),
        }
    }
}
