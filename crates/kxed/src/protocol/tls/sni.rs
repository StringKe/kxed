use arc_swap::ArcSwap;
use parking_lot::Mutex;
use rustls::server::{ClientHello, ResolvesServerCert};
use rustls::sign::CertifiedKey;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Default, Debug)]
struct SniTable {
    default: Option<Arc<CertifiedKey>>,
    exact: BTreeMap<String, Arc<CertifiedKey>>,
    wildcard: BTreeMap<String, Arc<CertifiedKey>>,
}

#[derive(Default, Debug)]
struct SniSources {
    disk_default: Option<Arc<CertifiedKey>>,
    disk_entries: Vec<(Vec<String>, Arc<CertifiedKey>)>,
    acme_entries: Vec<(Vec<String>, Arc<CertifiedKey>)>,
}

impl SniSources {
    fn build_table(&self) -> SniTable {
        let mut exact = BTreeMap::new();
        let mut wildcard = BTreeMap::new();
        for (domains, key) in &self.disk_entries {
            insert_domains(domains, key, &mut exact, &mut wildcard);
        }
        for (domains, key) in &self.acme_entries {
            insert_domains(domains, key, &mut exact, &mut wildcard);
        }
        let default = self
            .disk_default
            .clone()
            .or_else(|| self.acme_entries.first().map(|(_, key)| key.clone()));
        SniTable {
            default,
            exact,
            wildcard,
        }
    }
}

fn insert_domains(
    domains: &[String],
    key: &Arc<CertifiedKey>,
    exact: &mut BTreeMap<String, Arc<CertifiedKey>>,
    wildcard: &mut BTreeMap<String, Arc<CertifiedKey>>,
) {
    for raw in domains {
        let domain = normalize_name(raw);
        if let Some(suffix) = domain.strip_prefix("*.") {
            if !suffix.is_empty() {
                wildcard.insert(suffix.to_owned(), key.clone());
            }
        } else if !domain.is_empty() {
            exact.insert(domain, key.clone());
        }
    }
}

fn normalize_name(raw: &str) -> String {
    raw.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// 基于 `ArcSwap` 的多域名 SNI 证书解析器：精确匹配 -> 泛域名匹配 -> 默认证书回退。
/// 磁盘证书热重载与 ACME 自动续期分源维护，互不覆盖。
#[derive(Debug)]
pub(crate) struct SniReloadingResolver {
    table: ArcSwap<SniTable>,
    sources: Mutex<SniSources>,
}

impl SniReloadingResolver {
    pub(crate) fn new(
        disk_default: Option<Arc<CertifiedKey>>,
        disk_entries: Vec<(Vec<String>, Arc<CertifiedKey>)>,
    ) -> Self {
        let sources = SniSources {
            disk_default,
            disk_entries,
            acme_entries: Vec::new(),
        };
        let table = sources.build_table();
        Self {
            table: ArcSwap::from_pointee(table),
            sources: Mutex::new(sources),
        }
    }

    pub(crate) fn update_disk(
        &self,
        disk_default: Option<Arc<CertifiedKey>>,
        disk_entries: Vec<(Vec<String>, Arc<CertifiedKey>)>,
    ) {
        let mut sources = self.sources.lock();
        sources.disk_default = disk_default;
        sources.disk_entries = disk_entries;
        self.table.store(Arc::new(sources.build_table()));
    }

    #[cfg_attr(not(feature = "tls-acme"), allow(dead_code))]
    pub(crate) fn update_acme(&self, domains: Vec<String>, key: Arc<CertifiedKey>) {
        let mut sources = self.sources.lock();
        sources.acme_entries = vec![(domains, key)];
        self.table.store(Arc::new(sources.build_table()));
    }

    pub(crate) fn resolve_name(&self, server_name: Option<&str>) -> Option<Arc<CertifiedKey>> {
        let table = self.table.load();
        if let Some(raw) = server_name {
            let name = normalize_name(raw);
            if let Some(cert) = table.exact.get(&name) {
                return Some(cert.clone());
            }
            if let Some((_, parent)) = name.split_once('.') {
                if let Some(cert) = table.wildcard.get(parent) {
                    return Some(cert.clone());
                }
            }
        }
        table.default.clone()
    }
}

impl ResolvesServerCert for SniReloadingResolver {
    fn resolve(&self, hello: ClientHello<'_>) -> Option<Arc<CertifiedKey>> {
        self.resolve_name(hello.server_name())
    }
}
