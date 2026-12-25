use super::reload::parse_certified_key;
use super::sni::SniReloadingResolver;
use super::{record_not_after, record_reload};
use crate::plugin::{PluginResult, PluginStopToken};
use rustls::crypto::CryptoProvider;
use rustls::sign::CertifiedKey;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[derive(Clone)]
pub(super) struct WatchedCert {
    pub(super) domains: Vec<String>,
    pub(super) cert_path: PathBuf,
    pub(super) key_path: PathBuf,
    pub(super) cert_key_name: String,
    pub(super) key_key_name: String,
}

#[derive(Clone)]
pub(super) struct WatchedAcmeCache {
    pub(super) domains: Vec<String>,
    pub(super) cert_path: PathBuf,
    pub(super) key_path: PathBuf,
}

pub(super) type CertKeyPem = (Vec<u8>, Vec<u8>);

#[derive(PartialEq, Eq)]
pub(super) struct DiskSnapshot {
    pub(super) default: Option<CertKeyPem>,
    pub(super) entries: Vec<CertKeyPem>,
    pub(super) acme: Option<CertKeyPem>,
}

pub(super) struct Reloader {
    pub(super) reload_interval: Duration,
    pub(super) default_pair: Option<(PathBuf, PathBuf)>,
    pub(super) watched: Vec<WatchedCert>,
    pub(super) acme_cache: Option<WatchedAcmeCache>,
    pub(super) provider: Arc<CryptoProvider>,
    pub(super) resolver: Arc<SniReloadingResolver>,
    pub(super) last: DiskSnapshot,
}

impl Reloader {
    /// k8s Secret 卷是 `..data` 符号链接的原子替换，按内容轮询比文件事件更可靠。
    /// 任意新文件解析失败或密钥不匹配时继续使用在役证书，只计数并告警。
    pub(super) async fn run(mut self, stop: PluginStopToken) -> PluginResult {
        while kxed_core::fs_watch::wait_interval(self.reload_interval, &stop).await {
            self.poll().await;
        }
        Ok(())
    }

    #[cfg(all(test, feature = "tls-acme"))]
    pub(super) async fn poll_once(&mut self) {
        self.poll().await;
    }

    async fn poll(&mut self) {
        let default_pair = self.default_pair.clone();
        let watched = self.watched.clone();
        let acme_cache = self.acme_cache.clone();
        let read = tokio::task::spawn_blocking(move || {
            read_disk_snapshot(default_pair, &watched, acme_cache.as_ref())
        })
        .await;
        let snapshot = match read {
            Ok(Ok(snapshot)) => snapshot,
            Ok(Err(error)) => return reload_failed(&error),
            Err(error) => {
                return reload_failed(&format!("certificate reader task failed: {error}"));
            }
        };
        if snapshot == self.last {
            record_reload("unchanged");
            return;
        }
        let disk_changed =
            snapshot.default != self.last.default || snapshot.entries != self.last.entries;
        let acme_changed = snapshot.acme != self.last.acme;
        let parsed_disk = if disk_changed {
            match parse_disk_snapshot(&self.default_pair, &self.watched, &snapshot, &self.provider)
            {
                Ok(parsed) => Some(parsed),
                Err(error) => return reload_failed(&error),
            }
        } else {
            None
        };
        let parsed_acme = if acme_changed {
            match (&self.acme_cache, &snapshot.acme) {
                (Some(cache), Some((cert, key))) => match parse_certified_key(
                    cert,
                    key,
                    &format!("server.tls.acme.cache_dir {}", cache.cert_path.display()),
                    &format!("server.tls.acme.cache_dir {}", cache.key_path.display()),
                    &self.provider,
                ) {
                    Ok((certified, not_after)) => {
                        Some((cache.domains.clone(), Arc::new(certified), not_after))
                    }
                    Err(error) => return reload_failed(&error),
                },
                _ => None,
            }
        } else {
            None
        };
        let mut min_not_after: Option<i64> = None;
        if let Some((default_key, entries, disk_expiry)) = parsed_disk {
            self.resolver.update_disk(default_key, entries);
            if let Some(exp) = disk_expiry {
                update_min_expiry(&mut min_not_after, exp);
            }
        }
        if let Some((domains, key, acme_expiry)) = parsed_acme {
            self.resolver.update_acme(domains, key);
            update_min_expiry(&mut min_not_after, acme_expiry);
        }
        if let Some(not_after) = min_not_after {
            record_not_after(not_after);
        }
        self.last = snapshot;
        record_reload("ok");
        tracing::info!(target: "kxed::runtime", category = "tls", "TLS certificates reloaded");
    }
}

pub(super) fn read_disk_snapshot(
    default_pair: Option<(PathBuf, PathBuf)>,
    watched: &[WatchedCert],
    acme_cache: Option<&WatchedAcmeCache>,
) -> Result<DiskSnapshot, String> {
    let default = match default_pair {
        Some((cert_path, key_path)) => Some((
            read_file_err(&cert_path, "cert_path")?,
            read_file_err(&key_path, "key_path")?,
        )),
        None => None,
    };
    let mut entries = Vec::with_capacity(watched.len());
    for entry in watched {
        entries.push((
            read_file_err(&entry.cert_path, &entry.cert_key_name)?,
            read_file_err(&entry.key_path, &entry.key_key_name)?,
        ));
    }
    let acme = read_acme_snapshot(acme_cache)?;
    Ok(DiskSnapshot {
        default,
        entries,
        acme,
    })
}

fn read_acme_snapshot(acme_cache: Option<&WatchedAcmeCache>) -> Result<Option<CertKeyPem>, String> {
    let Some(cache) = acme_cache else {
        return Ok(None);
    };
    let cert = match std::fs::read(&cache.cert_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "server.tls.acme.cache_dir {} cannot be read: {}",
                cache.cert_path.display(),
                error.kind()
            ));
        }
    };
    let key = match std::fs::read(&cache.key_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(format!(
                "server.tls.acme.cache_dir {} cannot be read: {}",
                cache.key_path.display(),
                error.kind()
            ));
        }
    };
    Ok(Some((cert, key)))
}

fn read_file_err(path: &Path, key: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|error| {
        format!(
            "server.tls.{key} {} cannot be read: {}",
            path.display(),
            error.kind()
        )
    })
}

pub(super) type ParsedDiskCerts = (
    Option<Arc<CertifiedKey>>,
    Vec<(Vec<String>, Arc<CertifiedKey>)>,
    Option<i64>,
);

pub(super) fn parse_disk_snapshot(
    default_pair: &Option<(PathBuf, PathBuf)>,
    watched: &[WatchedCert],
    snapshot: &DiskSnapshot,
    provider: &CryptoProvider,
) -> Result<ParsedDiskCerts, String> {
    let mut min_not_after: Option<i64> = None;
    let default_key = match (default_pair, &snapshot.default) {
        (Some((cert_path, key_path)), Some((cert, key))) => {
            let (certified, not_after) = parse_certified_key(
                cert,
                key,
                &format!("server.tls.cert_path {}", cert_path.display()),
                &format!("server.tls.key_path {}", key_path.display()),
                provider,
            )?;
            update_min_expiry(&mut min_not_after, not_after);
            Some(Arc::new(certified))
        }
        _ => None,
    };
    let mut parsed_entries = Vec::with_capacity(watched.len());
    for (entry, (cert, key)) in watched.iter().zip(&snapshot.entries) {
        let (certified, not_after) = parse_certified_key(
            cert,
            key,
            &format!(
                "server.tls.{} {}",
                entry.cert_key_name,
                entry.cert_path.display()
            ),
            &format!(
                "server.tls.{} {}",
                entry.key_key_name,
                entry.key_path.display()
            ),
            provider,
        )?;
        update_min_expiry(&mut min_not_after, not_after);
        parsed_entries.push((entry.domains.clone(), Arc::new(certified)));
    }
    Ok((default_key, parsed_entries, min_not_after))
}

pub(super) fn update_min_expiry(target: &mut Option<i64>, candidate: i64) {
    *target = Some(match *target {
        Some(existing) => existing.min(candidate),
        None => candidate,
    });
}

fn reload_failed(error: &str) {
    record_reload("error");
    tracing::warn!(target: "kxed::runtime", category = "tls", error, "TLS certificate reload failed; the previous certificate stays in use");
}
