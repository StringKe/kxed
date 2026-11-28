use super::custom::ErasedChannel;
use super::{NotifyChannel, DATABASE, PUSH};
use kxed_core::plugin::PluginDeclaration;
use std::collections::btree_map::Entry;
use std::collections::BTreeMap;
use std::sync::Arc;

/// 通道名的字节上限，同时是 outbox 与死信 `channel` 列的宽度。
const MAX_CHANNEL_BYTES: usize = 32;

/// `NotifyPlugin::with_channel` 登记的通道。登记时的错误名字先记下，由 `check_config` 在预检与启动时一并报出。
#[derive(Clone, Default)]
pub(crate) struct ChannelRegistry {
    channels: BTreeMap<String, Arc<dyn ErasedChannel>>,
    defects: Vec<String>,
}

impl ChannelRegistry {
    pub fn register(&mut self, name: String, channel: impl NotifyChannel) {
        if let Err(defect) = valid_name(&name) {
            self.defects.push(defect);
            return;
        }
        match self.channels.entry(name) {
            Entry::Vacant(slot) => {
                slot.insert(Arc::new(channel));
            }
            Entry::Occupied(taken) => {
                let defect = format!("notify channel {:?} is registered twice", taken.key());
                self.defects.push(defect);
            }
        }
    }

    pub fn check(&self) -> Result<(), String> {
        match self.defects.first() {
            Some(defect) => Err(defect.clone()),
            None => Ok(()),
        }
    }

    pub fn declare(&self, dependencies: &mut PluginDeclaration) {
        for channel in self.channels.values() {
            channel.declare(dependencies);
        }
    }

    pub fn get(&self, name: &str) -> Option<&dyn ErasedChannel> {
        self.channels.get(name).map(|channel| &**channel)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.channels.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.channels.keys().map(String::as_str)
    }
}

fn valid_name(name: &str) -> Result<(), String> {
    if name == PUSH || name == DATABASE {
        return Err(format!(
            "notify channel {name:?} is built in and cannot be registered"
        ));
    }
    let valid = !name.is_empty()
        && name.len() <= MAX_CHANNEL_BYTES
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte)
        });
    if valid {
        Ok(())
    } else {
        Err(format!(
            "notify channel name {name:?} must be 1 to {MAX_CHANNEL_BYTES} bytes of [a-z0-9_.-]"
        ))
    }
}
