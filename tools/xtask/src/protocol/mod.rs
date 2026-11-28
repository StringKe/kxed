mod access;
pub(crate) mod http;
mod sockets;
mod websocket;
pub(crate) mod ws_client;

use crate::support::jwt::Signer;
use anyhow::{bail, Context, Result};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub struct Options {
    pub signer: Signer,
    pub host: String,
    pub http_host: String,
    pub public_only: bool,
    pub public_metrics_denied: bool,
    pub min_mapper_pids: usize,
    pub http_port: u16,
    pub tcp_port: u16,
    pub udp_port: u16,
    pub management_host: String,
    pub management_port: Option<u16>,
    pub wait_for_cron: bool,
}

pub fn run(args: Vec<String>) -> Result<()> {
    let Some(options) = Options::parse(args)? else {
        print_help();
        return Ok(());
    };
    check(&options)
}

pub fn check(options: &Options) -> Result<()> {
    http::check(options).context("HTTP and MapReduce")?;
    access::check(options).context("anonymous and non-operator rejection")?;
    websocket::check(options).context("WebSocket, Task and Event")?;
    sockets::check_tcp(options).context("TCP echo")?;
    sockets::check_udp(options).context("UDP echo and push")?;
    if options.wait_for_cron {
        http::check_cron(options)?;
    }
    println!(
        "PASS: JWT access, HTTP, WebSocket, TCP, UDP, immediate/delayed Task, MapReduce, Event and Presence protocol smoke"
    );
    Ok(())
}

impl Options {
    fn parse(args: Vec<String>) -> Result<Option<Self>> {
        let mut options = Parsed::default();
        let mut arguments = args.into_iter();
        while let Some(argument) = arguments.next() {
            let (key, inline) = argument
                .split_once('=')
                .map_or((argument.as_str(), None), |(key, value)| (key, Some(value)));
            match key {
                "--help" | "-h" => return Ok(None),
                "--public-metrics-denied" => flag(inline, &mut options.metrics_denied)?,
                "--wait-for-cron" => flag(inline, &mut options.wait_for_cron)?,
                "--host" => options.host = Some(value(key, inline, &mut arguments)?),
                "--http-host" => options.http_host = Some(value(key, inline, &mut arguments)?),
                "--public-only" => flag(inline, &mut options.public_only)?,
                "--jwt-key-file" => {
                    options.jwt_key_file = Some(PathBuf::from(value(key, inline, &mut arguments)?))
                }
                "--http-port" => options.http_port = Some(port(key, inline, &mut arguments)?),
                "--tcp-port" => options.tcp_port = Some(port(key, inline, &mut arguments)?),
                "--udp-port" => options.udp_port = Some(port(key, inline, &mut arguments)?),
                "--management-host" => {
                    options.management_host = Some(value(key, inline, &mut arguments)?)
                }
                "--management-port" => {
                    options.management_port = Some(port(key, inline, &mut arguments)?)
                }
                "--min-mapper-pids" => {
                    options.min_mapper_pids = Some(positive(key, inline, &mut arguments)?)
                }
                _ => bail!("unknown protocol-smoke option: {argument}"),
            }
        }
        let host = options.host.unwrap_or_else(|| "127.0.0.1".to_owned());
        let key_file = options
            .jwt_key_file
            .ok_or_else(|| anyhow::anyhow!("--jwt-key-file is required"))?;
        Ok(Some(Self {
            signer: Signer::from_file(&key_file)?,
            http_host: options.http_host.unwrap_or_else(|| host.clone()),
            management_host: options.management_host.unwrap_or_else(|| host.clone()),
            host,
            public_only: options.public_only,
            public_metrics_denied: options.metrics_denied,
            min_mapper_pids: options.min_mapper_pids.unwrap_or(1),
            http_port: options
                .http_port
                .ok_or_else(|| anyhow::anyhow!("--http-port is required"))?,
            tcp_port: options
                .tcp_port
                .ok_or_else(|| anyhow::anyhow!("--tcp-port is required"))?,
            udp_port: options
                .udp_port
                .ok_or_else(|| anyhow::anyhow!("--udp-port is required"))?,
            management_port: options.management_port,
            wait_for_cron: options.wait_for_cron,
        }))
    }
}

#[derive(Default)]
struct Parsed {
    jwt_key_file: Option<PathBuf>,
    host: Option<String>,
    http_host: Option<String>,
    public_only: bool,
    metrics_denied: bool,
    http_port: Option<u16>,
    tcp_port: Option<u16>,
    udp_port: Option<u16>,
    management_host: Option<String>,
    management_port: Option<u16>,
    min_mapper_pids: Option<usize>,
    wait_for_cron: bool,
}

fn flag(value: Option<&str>, destination: &mut bool) -> Result<()> {
    if value.is_some() {
        bail!("boolean flags do not accept a value");
    }
    *destination = true;
    Ok(())
}

fn value(
    name: &str,
    inline: Option<&str>,
    arguments: &mut impl Iterator<Item = String>,
) -> Result<String> {
    inline
        .map(str::to_owned)
        .or_else(|| arguments.next())
        .ok_or_else(|| anyhow::anyhow!("{name} requires a value"))
}

fn port(
    name: &str,
    inline: Option<&str>,
    arguments: &mut impl Iterator<Item = String>,
) -> Result<u16> {
    value(name, inline, arguments)?
        .parse()
        .map_err(|error| anyhow::anyhow!("invalid {name}: {error}"))
}

fn positive(
    name: &str,
    inline: Option<&str>,
    arguments: &mut impl Iterator<Item = String>,
) -> Result<usize> {
    let parsed = value(name, inline, arguments)?
        .parse::<usize>()
        .map_err(|error| anyhow::anyhow!("invalid {name}: {error}"))?;
    if parsed == 0 {
        bail!("{name} must be positive");
    }
    Ok(parsed)
}

pub(crate) fn retry<T>(
    description: &str,
    timeout: Duration,
    mut operation: impl FnMut() -> Result<T>,
) -> Result<T> {
    let deadline = Instant::now() + timeout;
    let mut last_error = None;
    while Instant::now() < deadline {
        match operation() {
            Ok(value) => return Ok(value),
            Err(error) => {
                last_error = Some(error);
                std::thread::sleep(Duration::from_millis(250));
            }
        }
    }
    let error = last_error
        .map(|error| format!("{error:#}"))
        .unwrap_or_else(|| "operation was not attempted".to_owned());
    bail!("{description} did not become ready: {error}")
}

fn print_help() {
    println!(
        "{}",
        concat!(
            "cargo xtask protocol-smoke \\\n",
            "  --jwt-key-file <path> \\\n",
            "  --http-port <port> --tcp-port <port> --udp-port <port> \\\n",
            "  [--host <host>] [--http-host <host>] [--public-only] \\\n",
            "  [--management-host <host>] [--management-port <port>] \\\n",
            "  [--public-metrics-denied] [--wait-for-cron] \\\n",
            "  [--min-mapper-pids <count>]"
        )
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(arguments: &[&str]) -> Result<Option<Options>> {
        let key = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(key.path(), Signer::random().unwrap().1).unwrap();
        let mut arguments: Vec<String> = arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect();
        arguments.push(format!("--jwt-key-file={}", key.path().display()));
        Options::parse(arguments)
    }

    #[test]
    fn protected_routes_require_a_signing_key_file() {
        let error = Options::parse(vec![
            "--http-port=1".to_owned(),
            "--tcp-port=2".to_owned(),
            "--udp-port=3".to_owned(),
        ])
        .err()
        .unwrap();
        assert!(error.to_string().contains("--jwt-key-file"), "{error}");
    }

    #[test]
    fn mapper_pid_threshold_is_positive_and_configurable() {
        let options = parse(&[
            "--http-port=1",
            "--tcp-port=2",
            "--udp-port=3",
            "--min-mapper-pids=2",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(options.min_mapper_pids, 2);

        let invalid = parse(&[
            "--http-port=1",
            "--tcp-port=2",
            "--udp-port=3",
            "--min-mapper-pids=0",
        ]);
        assert!(invalid.is_err());
    }

    #[test]
    fn management_requests_reach_a_separate_host_and_default_to_the_public_host() {
        let management = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = management.local_addr().unwrap().port();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = management.accept().unwrap();
            let mut request = Vec::new();
            let mut chunk = [0_u8; 1024];
            while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                let read = stream.read(&mut chunk).unwrap();
                assert_ne!(read, 0, "client closed before sending the request head");
                request.extend_from_slice(&chunk[..read]);
            }
            assert!(request.starts_with(b"GET /readyz HTTP/1.1\r\n"));
            stream
                .write_all(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 5\r\nconnection: close\r\n\r\nready",
                )
                .unwrap();
        });
        let management_port = format!("--management-port={port}");
        let options = parse(&[
            "--host=192.0.2.1",
            "--http-port=1",
            "--tcp-port=2",
            "--udp-port=3",
            "--management-host=127.0.0.1",
            &management_port,
        ])
        .unwrap()
        .unwrap();
        let response = http::operations(&options, "/readyz").unwrap();
        server.join().unwrap();
        assert_eq!(
            (response.status, response.body.as_slice()),
            (200, &b"ready"[..])
        );

        let defaulted = parse(&[
            "--host=198.51.100.7",
            "--http-port=1",
            "--tcp-port=2",
            "--udp-port=3",
        ])
        .unwrap()
        .unwrap();
        assert_eq!(defaulted.management_host, "198.51.100.7");
    }
}
