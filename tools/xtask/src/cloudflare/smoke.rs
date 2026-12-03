//! 对官网与在线演示 GET 关键路径，核对状态码（多数是 200，官网的未知路径是 404）与页面上的关键文字。本机与线上共用：`<base>` 是官网地址，它是 `https://<域名>` 时演示站默认取 `https://<子域>.<域名>`；回环地址只查官网，演示站用 `<名字>=<地址>` 显式给出。

use super::{Container, CONTAINERS};
use anyhow::{bail, Context, Result};
use std::io::Write;
use std::process::{Command, Stdio};

pub fn checks(container: &str) -> &'static [(&'static str, u16, &'static str)] {
    match container {
        "site" => &[
            ("/", 200, "用 Rust 写后端"),
            ("/", 200, "同一个查询，两种调用方式"),
            ("/", 200, "data-site-proof-form"),
            ("/", 200, "data-site-cluster-record"),
            ("/docs/guide/websocket", 200, "data-site-viewers-page"),
            ("/docs/guide/tasks", 200, "data-site-attach"),
            ("/docs/guide/tasks", 200, "统计全部文档"),
            ("/docs/guide/events", 200, "发布一次 DocRead"),
            ("/docs/guide/cron", 200, "正在读取计划的触发记录"),
            ("/docs/guide/residents", 200, "这个特性有用"),
            ("/docs/guide/procedures", 200, "调用 docs.search"),
            ("/docs", 200, "按任务找教程"),
            ("/docs/guide", 200, "快速上手"),
            ("/docs/concepts", 200, "运行模型与术语"),
            ("/docs/reference", 200, "配置与规格"),
            ("/docs/architecture", 200, "整体设计"),
            ("/docs/operations", 200, "打包与环境部署"),
            ("/docs/faq", 200, "排错速查"),
            ("/plugins", 200, "插件接入与 Cargo features"),
            ("/plugins", 200, "data-site-plugin-filter"),
            ("/docs/reference/otp", 200, "通用一次性验证码"),
            ("/docs/guide/start", 200, "在 GitHub 上编辑此页"),
            (
                "/docs/guide/start",
                200,
                "https://kxed.dev/docs/guide/start\" property=\"og:url\"",
            ),
            (
                "/docs/guide/start/",
                200,
                "https://kxed.dev/docs/guide/start\" rel=\"canonical\"",
            ),
            ("/docs/concepts/model", 200, "在 GitHub 上编辑此页"),
            ("/docs/reference/sdui", 200, "本文章节"),
            (
                "/docs/reference/spec/processes",
                200,
                "在 GitHub 上编辑此页",
            ),
            ("/docs/guide/01-start", 200, "在 GitHub 上编辑此页"),
            ("/docs/MODEL", 200, "在 GitHub 上编辑此页"),
            ("/docs/SPEC/10-n1n1-和进程能力", 200, "在 GitHub 上编辑此页"),
            (
                "/docs/reference/livecell/notifications",
                200,
                "通知和 realtime",
            ),
            ("/robots.txt", 200, "Sitemap: https://kxed.dev/sitemap.xml"),
            ("/llms.txt", 200, "https://kxed.dev/llms-full.txt"),
            ("/llms-full.txt", 200, "docs/guide/02-procedures.md"),
            (
                "/sitemap.xml",
                200,
                "https://kxed.dev/docs/reference/spec/processes",
            ),
            ("/vendor/mermaid.min.js", 200, "mermaid"),
            ("/brand/logo-horizontal-light.svg", 200, "<svg"),
            ("/examples", 200, "按任务找工程"),
            (
                "/examples/fly-tenant",
                200,
                "https://tenant.kxed.dev/account/login",
            ),
            (
                "/examples/hello",
                200,
                "git clone https://github.com/StringKe/kxed.git",
            ),
            ("/no-such-page", 404, "找不到这个页面"),
        ],
        "admin" => &[("/account/login", 200, "用户名")],
        "foundation" => &[("/", 200, "Page A"), ("/panel", 200, "Admin panel")],
        "tenant" => &[("/account/login", 200, "Username")],
        _ => &[],
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct Targets {
    pub sites: Vec<(&'static str, String)>,
}

impl Targets {
    pub fn parse(base: &str, overrides: &[String]) -> Result<Self> {
        let base = trimmed(base)?;
        let domain = base
            .strip_prefix("https://")
            .filter(|host| !host.contains([':', '/']) && host.contains('.'));
        let mut sites: Vec<(&'static str, String)> = CONTAINERS
            .iter()
            .filter_map(
                |container: &Container| match (container.subdomain, domain) {
                    ("", _) => Some((container.name, base.clone())),
                    (subdomain, Some(domain)) => {
                        Some((container.name, format!("https://{subdomain}.{domain}")))
                    }
                    (_, None) => None,
                },
            )
            .collect();
        for item in overrides {
            let Some((name, address)) = item.split_once('=') else {
                bail!("{item} is not <name>=<base>");
            };
            let Some(container) = CONTAINERS.iter().find(|container| container.name == name) else {
                bail!("unknown container {name}; expected one of site, admin, foundation, tenant");
            };
            let address = trimmed(address)?;
            match sites.iter_mut().find(|(site, _)| *site == container.name) {
                Some(site) => site.1 = address,
                None => sites.push((container.name, address)),
            }
        }
        Ok(Self { sites })
    }
}

fn trimmed(base: &str) -> Result<String> {
    if !base.starts_with("http://") && !base.starts_with("https://") {
        bail!("{base} must start with http:// or https://");
    }
    Ok(base.trim_end_matches('/').to_owned())
}

pub fn run(targets: &Targets) -> Result<()> {
    let mut failures = Vec::new();
    for (name, base) in &targets.sites {
        for (path, status, expected) in checks(name) {
            let url = format!("{base}{path}");
            match fetch(&url) {
                Ok((code, body)) if code == *status && body.contains(expected) => {
                    println!("PASS {name} {url}")
                }
                Ok((code, _)) if code == *status => {
                    failures.push(format!("{url} answered {code} without `{expected}`"))
                }
                Ok((code, _)) => failures.push(format!("{url} answered {code}, expected {status}")),
                Err(error) => failures.push(format!("{url}: {error:#}")),
            }
        }
    }
    for (name, base) in &targets.sites {
        if *name == "site" {
            let page = format!("{base}/docs/guide/start");
            match is_compressed(&page) {
                Ok(true) => println!("PASS {name} {page} is compressed"),
                Ok(false) => failures.push(format!(
                    "{page} answered without content-encoding to Accept-Encoding: gzip"
                )),
                Err(error) => failures.push(format!("{page}: {error:#}")),
            }
            match sitemap_failures(base) {
                Ok((count, bad)) if bad.is_empty() => {
                    println!("PASS {name} {base}/sitemap.xml: {count} addresses answer 200")
                }
                Ok((_, bad)) => failures.extend(bad),
                Err(error) => failures.push(format!("{base}/sitemap.xml: {error:#}")),
            }
            let uncacheable = super::cache::failures(base);
            if uncacheable.is_empty() {
                println!("PASS {name} {base} pages are public, cookie-free and revalidate by ETag");
            }
            failures.extend(uncacheable);
        }
    }
    for failure in &failures {
        println!("FAIL {failure}");
    }
    if !failures.is_empty() {
        bail!("{} smoke check(s) failed", failures.len());
    }
    Ok(())
}

/// 请求带 `Accept-Encoding: gzip` 时文档页的响应头要有 `content-encoding`：站点自己压缩，不能指望前面的代理。
fn is_compressed(url: &str) -> Result<bool> {
    let output = Command::new("curl")
        .args(["--silent", "--show-error", "--max-time", "60"])
        .args(["--retry", "3", "--retry-delay", "2"])
        .args([
            "--header",
            "X-Forwarded-For: 203.0.113.1",
            "--header",
            "X-Forwarded-Proto: https",
            "--header",
            "Accept-Encoding: gzip",
        ])
        .args(["--dump-header", "-", "--output", "/dev/null", url])
        .output()
        .context("could not run curl")?;
    if !output.status.success() {
        bail!(
            "curl failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&output.stdout)
        .lines()
        .any(|line| line.to_ascii_lowercase().starts_with("content-encoding:")))
}

const SITEMAP_ORIGIN: &str = "https://kxed.dev";

/// sitemap 的 `<loc>` 去掉站点域名后的路径；不在站点域名下的地址原样留下，由调用方判失败。
fn sitemap_paths(xml: &str) -> Vec<String> {
    xml.lines()
        .filter_map(|line| {
            let trimmed = line.trim();
            let after_open = trimmed.split_once("<loc>")?.1;
            let address = after_open.split_once("</loc>")?.0;
            Some(address.replace("&amp;", "&"))
        })
        .collect()
}

/// sitemap 列出的每个地址都要直接回 200（不跟随跳转）；单个 curl 进程复用连接按每秒不超过 50 个依次查完，避开站点按来源 IP 每秒 100 次的限流。
fn sitemap_failures(base: &str) -> Result<(usize, Vec<String>)> {
    let (code, xml) = fetch(&format!("{base}/sitemap.xml"))?;
    if code != 200 {
        bail!("answered {code}");
    }
    let addresses = sitemap_paths(&xml);
    if addresses.is_empty() {
        bail!("lists no address");
    }
    let mut failures = Vec::new();
    let mut urls = Vec::new();
    for address in &addresses {
        match address.strip_prefix(SITEMAP_ORIGIN) {
            Some(path) => urls.push(format!("{base}{path}")),
            None => failures.push(format!("sitemap lists {address}, outside {SITEMAP_ORIGIN}")),
        }
    }
    let mut config = String::new();
    for url in &urls {
        config.push_str(&format!("url = \"{url}\"\noutput = \"/dev/null\"\n"));
    }
    let mut child = Command::new("curl")
        .args(["--silent", "--show-error", "--rate", "50/s"])
        .args(["--max-time", "60", "--retry", "3", "--retry-delay", "2"])
        .args([
            "--header",
            "X-Forwarded-For: 203.0.113.1",
            "--header",
            "X-Forwarded-Proto: https",
        ])
        .args([
            "--write-out",
            "%{http_code} %{url_effective}\n",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .context("could not run curl")?;
    child
        .stdin
        .take()
        .context("curl has no stdin")?
        .write_all(config.as_bytes())
        .context("could not hand the sitemap addresses to curl")?;
    let output = child.wait_with_output().context("curl did not finish")?;
    if !output.status.success() {
        bail!(
            "curl failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let report = String::from_utf8_lossy(&output.stdout);
    let mut answered = 0;
    for line in report.lines() {
        let Some((code, url)) = line.split_once(' ') else {
            continue;
        };
        answered += 1;
        if code != "200" {
            failures.push(format!("{url} answered {code} but the sitemap lists it"));
        }
    }
    if answered != urls.len() {
        failures.push(format!(
            "curl reported {answered} of {} sitemap addresses",
            urls.len()
        ));
    }
    Ok((addresses.len(), failures))
}

/// 容器按 `forwarded_headers` 只认 Worker 写的转发头，缺失时回 503，直连容器时这里代写，经 Worker 时被覆盖；容器休眠后的首个请求要等冷启动，curl 按连接失败与 5xx 重试。
fn fetch(url: &str) -> Result<(u16, String)> {
    let output = Command::new("curl")
        .args([
            "--silent",
            "--show-error",
            "--location",
            "--max-time",
            "60",
            "--retry",
            "3",
            "--retry-delay",
            "2",
        ])
        .args([
            "--header",
            "X-Forwarded-For: 203.0.113.1",
            "--header",
            "X-Forwarded-Proto: https",
        ])
        .args(["--write-out", "\n%{http_code}", url])
        .output()
        .context("could not run curl")?;
    if !output.status.success() {
        bail!(
            "curl failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        );
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let (body, status) = text.rsplit_once('\n').unwrap_or(("", &text));
    Ok((
        status.trim().parse().context("curl printed no status")?,
        body.to_owned(),
    ))
}

#[cfg(test)]
mod tests {
    use super::sitemap_paths;

    #[test]
    fn sitemap_addresses_are_read_from_loc_lines() {
        let xml = "<?xml version=\"1.0\"?>\n<urlset>\n  <url><loc>https://kxed.dev/docs/guide</loc></url>\n  <url><loc>https://kxed.dev/a?x=1&amp;y=2</loc></url>\n</urlset>\n";
        assert_eq!(
            sitemap_paths(xml),
            ["https://kxed.dev/docs/guide", "https://kxed.dev/a?x=1&y=2"]
        );
    }
}
