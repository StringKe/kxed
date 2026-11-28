use std::path::PathBuf;

/// 控制器 guest 在 ssh 放置里相当于 AWS 方案的独立控制机，被测节点 guest 不会和它一起被暂停。
pub const CONTROLLER: Guest = Guest::new("ctl", 0);
pub const NODES: [Guest; 3] = [
    Guest::new("n1", 1),
    Guest::new("n2", 2),
    Guest::new("n3", 3),
];
pub const SSH_USER: &str = "kxed";
pub const NODE_BINARY_DIR: &str = "/opt/kxed/bin";
pub const CONTROLLER_BINARY_DIR: &str = "/opt/kxed/ctl";
pub const SHARED_DIR: &str = "/data/kxed-shared";
/// 宿主在 slirp 网络里的地址：guest 经它访问宿主回环上的数据库端口与 QMP。
pub const HOST_ALIAS: &str = "10.0.2.2";
pub const L2_PREFIX: &str = "192.168.77";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Guest {
    pub name: &'static str,
    slot: u16,
}

impl Guest {
    const fn new(name: &'static str, slot: u16) -> Self {
        Self { name, slot }
    }

    /// 私网地址：控制器 .10，节点 .11 起；Fabric 与 ssh 放置的 `KXED_BENCH_SSH_HOSTS` 都用它。
    pub fn address(self) -> String {
        format!("{L2_PREFIX}.{}", 10 + self.slot)
    }

    /// 宿主回环上的 ssh 入口，`vm` 子命令从宿主连 guest 都走这个端口。
    pub const fn ssh_port(self) -> u16 {
        22210 + self.slot
    }

    pub const fn qmp_port(self) -> u16 {
        44210 + self.slot
    }

    pub fn mac(self, interface: u8) -> String {
        format!("52:54:00:77:{interface:02x}:{:02x}", 10 + self.slot)
    }

    pub fn is_controller(self) -> bool {
        self == CONTROLLER
    }
}

pub fn all() -> Vec<Guest> {
    std::iter::once(CONTROLLER).chain(NODES).collect()
}

pub fn find(name: &str) -> Option<Guest> {
    all().into_iter().find(|guest| guest.name == name)
}

/// 镜像、磁盘、密钥与二进制都在被 git 忽略的 `.local/vm`，用完直接删目录即可。
pub fn directory() -> PathBuf {
    crate::support::workspace_root().join(".local").join("vm")
}

pub fn guest_directory(guest: Guest) -> PathBuf {
    directory().join(guest.name)
}

pub fn hub_socket() -> PathBuf {
    directory().join("hub.sock")
}

pub fn private_key() -> PathBuf {
    directory().join("id_ed25519")
}

pub fn binaries() -> PathBuf {
    directory().join("bin")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn every_guest_has_its_own_address_ports_and_macs() {
        let guests = all();
        let unique = |values: Vec<String>| values.iter().collect::<HashSet<_>>().len();
        assert_eq!(unique(guests.iter().map(|g| g.address()).collect()), 4);
        assert_eq!(unique(guests.iter().map(|g| g.mac(0)).collect()), 4);
        assert_eq!(
            unique(guests.iter().map(|g| g.ssh_port().to_string()).collect()),
            4
        );
        assert_eq!(
            unique(guests.iter().map(|g| g.qmp_port().to_string()).collect()),
            4
        );
        assert_ne!(CONTROLLER.mac(0), CONTROLLER.mac(1));
    }

    #[test]
    fn node_hosts_follow_the_controller_and_are_found_by_name() {
        assert_eq!(CONTROLLER.address(), "192.168.77.10");
        assert_eq!(NODES[2].address(), "192.168.77.13");
        assert_eq!(find("n2"), Some(NODES[1]));
        assert_eq!(find("n9"), None);
    }
}
