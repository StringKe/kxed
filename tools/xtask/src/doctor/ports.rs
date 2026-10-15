use crate::support::smoke_ports::{SmokePorts, BASE_VARIABLE};
use crate::{default_process_smoke, livecell_cluster_smoke, task_cluster_smoke};
use anyhow::Result;
use std::net::{TcpListener, UdpSocket};
use std::process::{Command, Stdio};

fn smoke_ports() -> Result<Vec<SmokePorts>> {
    let mut ports = vec![default_process_smoke::ports()?];
    ports.extend(livecell_cluster_smoke::ports()?);
    ports.extend(task_cluster_smoke::spawn::ports()?);
    Ok(ports)
}

/// 被占用的端口连同占用进程一起报出，不必再手工 lsof。
pub(super) fn busy_smoke_ports() -> Result<Vec<String>> {
    let mut busy = Vec::new();
    for ports in smoke_ports()? {
        for port in [ports.http, ports.tcp, ports.cluster] {
            if TcpListener::bind(("127.0.0.1", port)).is_err() {
                busy.push(format!(
                    "TCP 127.0.0.1:{port} is in use{}; free it or set {BASE_VARIABLE}",
                    holder("TCP", port)
                ));
            }
        }
        for port in [ports.udp, ports.gossip] {
            if UdpSocket::bind(("127.0.0.1", port)).is_err() {
                busy.push(format!(
                    "UDP 127.0.0.1:{port} is in use{}; free it or set {BASE_VARIABLE}",
                    holder("UDP", port)
                ));
            }
        }
    }
    Ok(busy)
}

fn holder(protocol: &str, port: u16) -> String {
    let mut command = Command::new("lsof");
    command.args(["-nP", &format!("-i{protocol}:{port}")]);
    if protocol == "TCP" {
        command.arg("-sTCP:LISTEN");
    }
    let Ok(output) = command.stderr(Stdio::null()).output() else {
        return String::new();
    };
    let processes: Vec<String> = String::from_utf8_lossy(&output.stdout)
        .lines()
        .skip(1)
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            Some(format!("{} pid {}", fields.next()?, fields.next()?))
        })
        .collect();
    match processes.as_slice() {
        [] => String::new(),
        _ => format!(" by {}", processes.join(", ")),
    }
}
