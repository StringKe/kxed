use super::reload::parse_certified_key;
use instant_acme::{LetsEncrypt, ZeroSsl};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use rustls::sign::CertifiedKey;
use std::collections::BTreeSet;
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const ACCOUNT_FILE: &str = "account.json";
pub(super) const CERT_FILE: &str = "cert.pem";
pub(super) const KEY_FILE: &str = "key.pem";
pub(super) const LOCK_FILE: &str = "acme.lock";

/// `acme.cache_dir` 跨进程排他锁，防止多进程并发下单撞限流或写坏 `account.json`。
pub(super) struct AcmeCacheLock {
    file: std::fs::File,
}

impl Drop for AcmeCacheLock {
    fn drop(&mut self) {
        let _ = self.file.unlock();
    }
}

pub(super) async fn acquire_cache_lock(cache_dir: &Path) -> Result<AcmeCacheLock, String> {
    let lock_path = cache_dir.join(LOCK_FILE);
    tokio::task::spawn_blocking(move || {
        let file = open_lock_file(&lock_path)?;
        file.lock()
            .map_err(|error| format!("cannot lock {}: {error}", lock_path.display()))?;
        Ok(AcmeCacheLock { file })
    })
    .await
    .map_err(|error| format!("ACME cache lock task failed: {error}"))?
}

#[cfg(test)]
pub(super) fn try_acquire_cache_lock(cache_dir: &Path) -> Result<Option<AcmeCacheLock>, String> {
    let lock_path = cache_dir.join(LOCK_FILE);
    let file = open_lock_file(&lock_path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(AcmeCacheLock { file })),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(error)) => {
            Err(format!("cannot try_lock {}: {error}", lock_path.display()))
        }
    }
}

fn open_lock_file(lock_path: &Path) -> Result<std::fs::File, String> {
    std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(lock_path)
        .map_err(|error| format!("cannot open {}: {error}", lock_path.display()))
}

pub(super) struct CachedCert {
    pub(super) key: CertifiedKey,
    pub(super) not_after: i64,
    pub(super) needs_renewal: bool,
}

pub(super) fn resolve_directory_url(directory: &str) -> &str {
    match directory {
        "letsencrypt" => LetsEncrypt::Production.url(),
        "letsencrypt-staging" => LetsEncrypt::Staging.url(),
        "zerossl" => ZeroSsl::Production.url(),
        custom => custom,
    }
}

/// 尝试从 `cache_dir` 加载未过期的缓存证书；若缺失、损坏或已过期则返回 `None`。
pub(super) fn load_cached_cert(
    cache_dir: &Path,
    domains: &[String],
    renew_before: Duration,
    provider: &CryptoProvider,
) -> Option<CachedCert> {
    let cert_path = cache_dir.join(CERT_FILE);
    let key_path = cache_dir.join(KEY_FILE);
    let cert_pem = std::fs::read(&cert_path).ok()?;
    let key_pem = std::fs::read(&key_path).ok()?;
    let cert_label = format!("acme cache {}", cert_path.display());
    let key_label = format!("acme cache {}", key_path.display());
    let (key, not_after) =
        parse_certified_key(&cert_pem, &key_pem, &cert_label, &key_label, provider).ok()?;
    let now = now_unix();
    if not_after <= now {
        return None;
    }
    let covers_domains = cert_covers_domains(&cert_pem, domains);
    let renew_secs = i64::try_from(renew_before.as_secs()).unwrap_or(i64::MAX);
    let needs_renewal = !covers_domains || now.saturating_add(renew_secs) >= not_after;
    Some(CachedCert {
        key,
        not_after,
        needs_renewal,
    })
}

fn cert_covers_domains(cert_pem: &[u8], expected: &[String]) -> bool {
    let Some(Ok(leaf)) = CertificateDer::pem_slice_iter(cert_pem).next() else {
        return false;
    };
    let Ok((_, parsed)) = x509_parser::parse_x509_certificate(&leaf) else {
        return false;
    };
    let mut san_names = BTreeSet::new();
    if let Ok(Some(ext)) = parsed.subject_alternative_name() {
        for name in &ext.value.general_names {
            if let x509_parser::extensions::GeneralName::DNSName(dns) = name {
                san_names.insert(dns.trim_end_matches('.').to_ascii_lowercase());
            }
        }
    }
    expected
        .iter()
        .all(|domain| san_names.contains(&domain.trim_end_matches('.').to_ascii_lowercase()))
}

pub(super) fn atomic_write(path: &Path, data: &[u8], secret: bool) -> Result<(), String> {
    let mode = Some(if secret { 0o600 } else { 0o644 });
    kxed_utils::fs::atomic_write(path, data, mode)
        .map_err(|error| format!("cannot write {}: {error}", path.display()))
}

pub(super) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
