//! kxed.dev 的 Cloudflare Containers 部署：官网与三个在线演示各一个容器，Worker 入口在 `deploy/cloudflare/`；镜像不在 Docker 里编译，本机用 cargo-zigbuild 交叉编译出 linux/amd64 二进制，镜像只复制二进制与资源。

mod build;
mod cache;
mod smoke;

use anyhow::{bail, Result};

pub const USAGE: &str = "cloudflare build | deploy | smoke <base> [<name>=<base>]...";

/// 部署目录，`wrangler.jsonc` 与 Worker 入口在这里。
pub const DEPLOY_DIR: &str = "deploy/cloudflare";
/// 与 `deploy/cloudflare/package.json` 固定的版本一致。
pub const WRANGLER: &str = "wrangler@4.166.0";

/// 一个容器：上下文目录名、示例目录、二进制名与在线地址的子域（官网为空）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Container {
    pub name: &'static str,
    pub example: &'static str,
    pub subdomain: &'static str,
}

impl Container {
    pub fn binary(&self) -> String {
        format!("kxed-example-{}", self.example)
    }
}

pub const CONTAINERS: [Container; 4] = [
    Container {
        name: "site",
        example: "site",
        subdomain: "",
    },
    Container {
        name: "admin",
        example: "full-admin",
        subdomain: "admin",
    },
    Container {
        name: "foundation",
        example: "livecell-foundation",
        subdomain: "foundation",
    },
    Container {
        name: "tenant",
        example: "fly-tenant",
        subdomain: "tenant",
    },
];

#[derive(Debug, PartialEq, Eq)]
enum Command {
    Build,
    Deploy,
    Smoke(smoke::Targets),
}

fn parse(args: &[String]) -> Result<Command> {
    match args.split_first() {
        Some((command, [])) if command == "build" => Ok(Command::Build),
        Some((command, [])) if command == "deploy" => Ok(Command::Deploy),
        Some((command, [base, overrides @ ..])) if command == "smoke" => {
            Ok(Command::Smoke(smoke::Targets::parse(base, overrides)?))
        }
        _ => bail!("usage: cargo xtask {USAGE}"),
    }
}

pub fn run(args: Vec<String>) -> Result<()> {
    match parse(&args)? {
        Command::Build => build::run(false),
        Command::Deploy => build::run(true),
        Command::Smoke(targets) => smoke::run(&targets),
    }
}

#[cfg(test)]
mod tests;
