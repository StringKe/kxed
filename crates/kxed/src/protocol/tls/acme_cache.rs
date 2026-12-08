use super::reload::parse_certified_key;
use instant_acme::{LetsEncrypt, ZeroSsl};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::pem::PemObject;
use rustls::pki_types::CertificateDer;
use rustls::sign::CertifiedKey;
use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub(super) const ACCOUNT_FILE: &str = "account.json";
pub(super) const CERT_FILE: &str = "cert.pem";
pub(super) const KEY_FILE: &str = "key.pem";

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp = parent.join(format!(".kxed-acme-{}-{seq}.tmp", std::process::id()));
    let mut file = open_temp_file(&tmp, secret)
        .map_err(|error| format!("cannot create {}: {error}", tmp.display()))?;
    file.write_all(data)
        .and_then(|()| file.sync_all())
        .map_err(|error| {
            let _ = std::fs::remove_file(&tmp);
            format!("cannot write {}: {error}", tmp.display())
        })?;
    drop(file);
    std::fs::rename(&tmp, path).map_err(|error| {
        let _ = std::fs::remove_file(&tmp);
        format!("cannot replace {}: {error}", path.display())
    })
}

#[cfg(unix)]
fn open_temp_file(path: &Path, secret: bool) -> std::io::Result<std::fs::File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mode = if secret { 0o600 } else { 0o644 };
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(mode)
        .open(path)
}

#[cfg(not(unix))]
fn open_temp_file(path: &Path, _secret: bool) -> std::io::Result<std::fs::File> {
    std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
}

pub(super) fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
