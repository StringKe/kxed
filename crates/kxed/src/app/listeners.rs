use crate::runtime::validate_listener_name;
use crate::ListenerBinds;
use std::panic::Location;

/// `App::tcp` / `App::udp` 登记的一个具名监听，记下注册位置供同名冲突报错。
pub(crate) struct Named<S> {
    pub(crate) name: String,
    pub(crate) service: S,
    pub(crate) at: &'static Location<'static>,
}

pub(crate) struct Listeners<S> {
    pub(crate) entries: Vec<Named<S>>,
}

impl<S> Default for Listeners<S> {
    fn default() -> Self {
        Self {
            entries: Vec::new(),
        }
    }
}

impl<S> Listeners<S> {
    pub(crate) fn push(&mut self, name: String, service: S, at: &'static Location<'static>) {
        self.entries.push(Named { name, service, at });
    }

    pub(crate) fn contains(&self, name: &str) -> bool {
        self.entries.iter().any(|entry| entry.name == name)
    }

    /// 在任何端口绑定之前检查：名称非法或同名注册两次时报错，同名冲突给出两处调用位置。
    pub(crate) fn check(&self, method: &str) -> Result<(), String> {
        for (index, entry) in self.entries.iter().enumerate() {
            let path = format!("App::{method}(\"{}\") at {}", entry.name, entry.at);
            validate_listener_name(&path, &entry.name).map_err(|error| error.to_string())?;
            if let Some(first) = self.entries[..index]
                .iter()
                .find(|first| first.name == entry.name)
            {
                return Err(format!(
                    "App::{method}(\"{}\") is registered twice: first at {}, again at {}",
                    entry.name, first.at, entry.at
                ));
            }
        }
        Ok(())
    }

    /// 配置了地址却没有对应注册的名字多半是拼写错误，按 fail-closed 拒绝。
    pub(crate) fn check_configured(
        &self,
        method: &str,
        binds: &ListenerBinds,
    ) -> Result<(), String> {
        match binds.named.keys().find(|name| !self.contains(name)) {
            Some(name) => Err(format!(
                "server.{method}.listeners.{name} is configured but no App::{method}(\"{name}\") is registered"
            )),
            None => Ok(()),
        }
    }
}
