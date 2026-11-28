use super::layout::{
    self, CONTROLLER, CONTROLLER_BINARY_DIR, HOST_ALIAS, NODES, NODE_BINARY_DIR, SHARED_DIR,
    SSH_USER,
};
use super::{provision, ssh};
use anyhow::Result;

/// 每台节点的 PID 起点互不重叠：控制器按 PID 识别 worker，不同机器上相同的 PID 会被拒绝。
const PID_STRIDE: u32 = 10_000;

/// 编排进程在控制机上运行，节点由它经 ssh 拉起；变量与 `benchmark/aws/README.md` 的参考环境同一组。
fn environment() -> Vec<(String, String)> {
    let hosts: Vec<String> = NODES.iter().map(|guest| guest.address()).collect();
    let qmp: Vec<String> = NODES
        .iter()
        .map(|guest| format!("{HOST_ALIAS}:{}", guest.qmp_port()))
        .collect();
    [
        ("KXED_BENCH_LAUNCHER", "ssh".to_owned()),
        ("KXED_BENCH_SSH_HOSTS", hosts.join(",")),
        ("KXED_BENCH_SSH_USER", SSH_USER.to_owned()),
        ("KXED_BENCH_SSH_BINARY_DIR", NODE_BINARY_DIR.to_owned()),
        ("KXED_BENCH_SHARED_DIR", SHARED_DIR.to_owned()),
        ("KXED_BENCH_SSH_NETFILTER", "1".to_owned()),
        ("KXED_BENCH_SSH_QMP", qmp.join(",")),
    ]
    .into_iter()
    .map(|(name, value)| (name.to_owned(), value))
    .collect()
}

/// 数据库在宿主回环上：guest 经 slirp 的宿主别名访问，规则按 IPv4 字面量匹配所以必须换成别名。
pub fn guest_url(url: &str) -> String {
    url.replace("127.0.0.1", HOST_ALIAS)
        .replace("localhost", HOST_ALIAS)
}

/// 每次运行前重置节点 PID 起点并对时：guest 之间的墙钟偏差会进入跨实例的时间戳判定。
pub fn prepare() -> Result<()> {
    for (slot, guest) in NODES.iter().enumerate() {
        let base = PID_STRIDE * (slot as u32 + 1);
        ssh::run(
            *guest,
            &format!("echo {base} | sudo tee /proc/sys/kernel/ns_last_pid >/dev/null"),
        )?;
    }
    provision::align_clocks()
}

fn quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', r"'\''"))
}

/// 在控制机上运行一个 bench binary 并转发输出；`extra` 是调用者追加的变量，不能覆盖放置变量。
pub fn run(binary: &str, args: &[&str], extra: &[(String, String)]) -> Result<(bool, String)> {
    prepare()?;
    let mut words = vec![format!("cd {CONTROLLER_BINARY_DIR} && exec env")];
    let fixed = environment();
    for (name, value) in extra {
        if !fixed.iter().any(|(fixed, _)| fixed == name) {
            words.push(quote(&format!("{name}={value}")));
        }
    }
    for (name, value) in &fixed {
        words.push(quote(&format!("{name}={value}")));
    }
    words.push(format!("./{binary}"));
    words.extend(args.iter().map(|arg| quote(arg)));
    ssh::stream(CONTROLLER, &words.join(" "))
}

/// 控制机上有 binary 且四台 guest 都在运行时才能跑场景；缺条件返回原因，调用方记 UNKNOWN。
pub fn unavailable() -> Option<String> {
    if super::qemu::firmware_directory().is_err() {
        return Some("qemu-system-aarch64 is not installed (brew install qemu)".into());
    }
    for guest in layout::all() {
        if !super::qemu::is_running(guest) {
            return Some(format!(
                "guest {} is not running; start the environment with `cargo xtask vm up`",
                guest.name
            ));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_database_urls_are_rewritten_to_the_host_alias() {
        assert_eq!(
            guest_url("postgres://u:p@127.0.0.1:25432/kxed_bench"),
            "postgres://u:p@10.0.2.2:25432/kxed_bench"
        );
    }

    #[test]
    fn placement_variables_cover_hosts_netfilter_and_one_qmp_endpoint_per_node() {
        let environment = environment();
        let value = |name: &str| {
            environment
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(
            value("KXED_BENCH_SSH_HOSTS"),
            Some("192.168.77.11,192.168.77.12,192.168.77.13")
        );
        assert_eq!(value("KXED_BENCH_SSH_NETFILTER"), Some("1"));
        assert_eq!(
            value("KXED_BENCH_SSH_QMP"),
            Some("10.0.2.2:44211,10.0.2.2:44212,10.0.2.2:44213")
        );
    }

    #[test]
    fn arguments_with_quotes_survive_the_remote_shell() {
        assert_eq!(quote("a'b"), r"'a'\''b'");
    }
}
