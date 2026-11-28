use super::layout::{self, Guest, CONTROLLER_BINARY_DIR, NODE_BINARY_DIR, SHARED_DIR, SSH_USER};
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::process::Command;

/// 首次启动的 cloud-init 配置：账号、私网地址、防火墙与 NFS 软件包；二进制与 NFS 挂载由 `vm up` 与 `vm push` 之后补。
pub fn user_data(guest: Guest, public_key: &str, private_key: &str) -> String {
    let mut text = format!(
        "#cloud-config\nhostname: {name}\nmanage_etc_hosts: true\nssh_pwauth: false\nusers:\n  - name: {SSH_USER}\n    shell: /bin/bash\n    lock_passwd: true\n    sudo: ALL=(ALL) NOPASSWD:ALL\n    ssh_authorized_keys:\n      - {public_key}\npackages:\n  - iptables\n  - nfs-common\n  - rsync\n  - chrony\n",
        name = guest.name,
        public_key = public_key.trim(),
    );
    if guest.is_controller() {
        text.push_str("  - nfs-kernel-server\n");
        text.push_str(&format!(
            "write_files:\n  - path: /home/{SSH_USER}/.ssh/id_ed25519\n    permissions: '0600'\n    defer: true\n    owner: {SSH_USER}:{SSH_USER}\n    content: |\n{key}",
            key = indent(private_key, 6),
        ));
    }
    text.push_str("runcmd:\n");
    for line in runcmd(guest) {
        text.push_str(&format!("  - {line}\n"));
    }
    text
}

fn runcmd(guest: Guest) -> Vec<String> {
    let mut commands = vec![
        "systemctl disable --now systemd-timesyncd || true".to_owned(),
        "systemctl disable --now chrony || true".to_owned(),
        format!("mkdir -p {NODE_BINARY_DIR} {CONTROLLER_BINARY_DIR} {SHARED_DIR}"),
        format!(
            "chown {SSH_USER}:{SSH_USER} {NODE_BINARY_DIR} {CONTROLLER_BINARY_DIR} {SHARED_DIR}"
        ),
    ];
    if guest.is_controller() {
        commands.push(format!(
            "echo '{SHARED_DIR} {}.0/24(rw,sync,no_subtree_check,no_root_squash)' > /etc/exports",
            layout::L2_PREFIX
        ));
        commands.push("systemctl enable --now nfs-server".to_owned());
        commands.push(format!(
            "printf 'local stratum 10\\nallow {}.0/24\\ndriftfile /var/lib/chrony/chrony.drift\\n' > /etc/chrony/chrony.conf",
            layout::L2_PREFIX
        ));
        commands.push("systemctl enable chrony && systemctl restart chrony".to_owned());
        commands.push("exportfs -ra".to_owned());
    }
    commands
}

pub fn meta_data(guest: Guest) -> String {
    format!(
        "instance-id: kxed-vm-{name}\nlocal-hostname: {name}\n",
        name = guest.name
    )
}

/// 两块网卡按 MAC 绑定：0 号走 slirp 取得上游与宿主别名，1 号是节点之间的私网。
pub fn network_config(guest: Guest) -> String {
    format!(
        "version: 2\nethernets:\n  uplink:\n    match:\n      macaddress: \"{up}\"\n    set-name: uplink\n    dhcp4: true\n  lan:\n    match:\n      macaddress: \"{lan}\"\n    set-name: lan\n    addresses: [{address}/24]\n",
        up = guest.mac(0),
        lan = guest.mac(1),
        address = guest.address(),
    )
}

fn indent(text: &str, spaces: usize) -> String {
    let pad = " ".repeat(spaces);
    text.lines().map(|line| format!("{pad}{line}\n")).collect()
}

/// `hdiutil` 的 Joliet 目录保留 cloud-init 要求的小写文件名；卷标必须是 `cidata`。
pub fn build_iso(guest: Guest, public_key: &str, private_key: &str) -> Result<PathBuf> {
    let directory = layout::guest_directory(guest);
    let staging = directory.join("seed");
    std::fs::create_dir_all(&staging)?;
    write(
        &staging,
        "user-data",
        &user_data(guest, public_key, private_key),
    )?;
    write(&staging, "meta-data", &meta_data(guest))?;
    write(&staging, "network-config", &network_config(guest))?;
    let target = directory.join("seed");
    let iso = directory.join("seed.iso");
    if iso.exists() {
        std::fs::remove_file(&iso)?;
    }
    crate::support::run(
        Command::new("hdiutil")
            .args([
                "makehybrid",
                "-iso",
                "-joliet",
                "-default-volume-name",
                "cidata",
                "-o",
            ])
            .arg(&iso)
            .arg(&target),
    )?;
    Ok(iso)
}

fn write(directory: &Path, name: &str, text: &str) -> Result<()> {
    let path = directory.join(name);
    std::fs::write(&path, text).with_context(|| format!("write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_controller_serves_nfs_and_holds_the_private_key() {
        let controller = user_data(layout::CONTROLLER, "ssh-ed25519 AAAA test", "KEY\nBODY\n");
        assert!(controller.contains("nfs-kernel-server"));
        assert!(controller.contains("      KEY\n      BODY\n"));
        assert!(controller.contains("exportfs -ra"));
        let node = user_data(layout::NODES[0], "ssh-ed25519 AAAA test", "KEY\n");
        assert!(!node.contains("nfs-kernel-server") && !node.contains("KEY"));
        assert!(node.contains("hostname: n1") && node.contains("ssh-ed25519 AAAA test"));
    }

    #[test]
    fn network_config_binds_both_interfaces_by_mac_and_gives_the_private_address() {
        let text = network_config(layout::NODES[1]);
        assert!(text.contains(&layout::NODES[1].mac(0)));
        assert!(text.contains(&layout::NODES[1].mac(1)));
        assert!(text.contains("192.168.77.12/24"));
    }
}
