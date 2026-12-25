use super::layout::{self, CONTROLLER, Guest, NODES, SHARED_DIR};
use super::ssh;
use anyhow::{Result, bail};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 节点以与控制机相同的路径挂载 NFS 共享目录，和 AWS 参考环境一致；控制机直接用本地目录。
pub fn mount_shared(guest: Guest) -> Result<()> {
    if guest.is_controller() {
        return Ok(());
    }
    let command = format!(
        "sudo mkdir -p {SHARED_DIR} && {{ mountpoint -q {SHARED_DIR} || sudo mount -t nfs {}:{SHARED_DIR} {SHARED_DIR}; }}",
        CONTROLLER.address()
    );
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        match ssh::run(guest, &command) {
            Ok(_) => return Ok(()),
            Err(error) if Instant::now() >= deadline => return Err(error),
            Err(_) => std::thread::sleep(Duration::from_secs(2)),
        }
    }
}

/// 控制机上的 Redis 与 Valkey：T-DS 按 `MONITOR` 里的来源地址认出被切断的进程，经 slirp 访问宿主时三台节点的来源地址相同。
/// 两个包的默认端口都是 6379，Valkey 先改到自己的端口，Redis 才能起来。
const KEY_VALUE: [(&str, &str, &str, u16); 2] = [
    ("valkey", "valkey-server", "/etc/valkey/valkey.conf", 6380),
    ("redis", "redis-server", "/etc/redis/redis.conf", 6379),
];

/// 节点经私网访问控制机上的数据源；持久化配置与测试服务的专用容器一致（AOF `always`、`noeviction`）。
pub fn key_value_url(scheme: &str) -> Option<String> {
    let (_, _, _, port) = KEY_VALUE.iter().find(|(name, ..)| *name == scheme)?;
    Some(format!("{scheme}://{}:{port}/0", CONTROLLER.address()))
}

/// 幂等：已追加过配置的服务只确认在运行。valkey 只在 bookworm-backports 里有。
pub fn key_value_stores() -> Result<()> {
    ssh::run(
        CONTROLLER,
        "sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q redis-server && sudo DEBIAN_FRONTEND=noninteractive apt-get install -y -q -t bookworm-backports valkey-server",
    )?;
    for (_, service, config, port) in KEY_VALUE {
        let settings = format!(
            "bind 0.0.0.0\\nport {port}\\nprotected-mode no\\nappendonly yes\\nappendfsync always\\nmaxmemory-policy noeviction\\n"
        );
        ssh::run(
            CONTROLLER,
            &format!(
                "sudo grep -q '^maxmemory-policy noeviction$' {config} || printf '{settings}' | sudo tee -a {config} >/dev/null; sudo systemctl restart {service}"
            ),
        )?;
    }
    Ok(())
}

fn now_micros() -> i128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_micros() as i128)
}

/// 按宿主时间一次性设定；ssh 往返的一半是设定精度。
pub fn set_clock(guest: Guest) -> Result<()> {
    let seconds = now_micros() as f64 / 1e6;
    ssh::run(guest, &format!("sudo date -u -s @{seconds:.6} >/dev/null"))?;
    Ok(())
}

/// 偏差取远端读数与本机往返中点之差：正值表示 guest 的钟比宿主快。
pub fn offset_micros(guest: Guest) -> Result<i128> {
    let before = now_micros();
    let output = ssh::run(guest, "date +%s%N")?;
    let after = now_micros();
    let nanos: i128 = output.trim().parse()?;
    Ok(nanos / 1_000 - (before + after) / 2)
}

/// guest 之间的最大钟差超过 `limit` 时，跨实例按墙钟时间戳判定的场景不能在其上运行；与宿主的绝对偏差不影响判定，只有 guest 互相之间的差值有意义。
pub fn check_clocks(limit: Duration) -> Result<Vec<(Guest, i128)>> {
    let mut offsets = Vec::new();
    for guest in layout::all() {
        offsets.push((guest, offset_micros(guest)?));
    }
    let limit = limit.as_micros() as i128;
    let values = offsets.iter().map(|(_, offset)| *offset);
    let spread = values.clone().max().unwrap_or(0) - values.min().unwrap_or(0);
    if spread > limit {
        bail!(
            "guest clocks spread {spread}us, more than {limit}us: {offsets:?}; run `cargo xtask vm clock`"
        );
    }
    Ok(offsets)
}

/// 控制机按宿主时间设定并充当 chrony 时间源；节点各做一次 `chronyd -q` 对齐到它，对齐后不留常驻守护进程，整机暂停场景里 guest 钟冻结的状态因此不会被 NTP 悄悄修正。
pub fn align_clocks() -> Result<()> {
    set_clock(CONTROLLER)?;
    let source = CONTROLLER.address();
    for guest in NODES {
        ssh::run(
            guest,
            &format!("sudo chronyd -q 'server {source} iburst minpoll 0'"),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_value_stores_listen_on_the_controller_private_address_with_distinct_ports() {
        assert_eq!(
            key_value_url("redis").as_deref(),
            Some("redis://192.168.77.10:6379/0")
        );
        assert_eq!(
            key_value_url("valkey").as_deref(),
            Some("valkey://192.168.77.10:6380/0")
        );
        assert_eq!(key_value_url("pg"), None);
    }
}
