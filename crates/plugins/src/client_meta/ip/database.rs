use crate::client_meta::ip::IpError;
use arc_swap::ArcSwap;
use maxminddb::Reader;
use serde::{Deserialize, Serialize};
use std::net::IpAddr;
use std::path::Path;

/// 单条 IP 地址查询结果；具体填充字段取决于加载的 MMDB 类型（Country、City、ASN 或 Enterprise），缺失字段为 `None`。
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct IpInfo {
    /// ISO 3166-1 alpha-2 国家代码（大写，例如 `IN`），取 IP 所在地，不是注册地。
    pub country: Option<String>,
    /// ISO 3166-2 一级行政区代码中国家之后的部分（例如 `KA`），取最大的一级。
    pub region: Option<String>,
    /// 自治系统号。
    pub asn: Option<u32>,
}

impl IpInfo {
    /// 保留本实例中已解析的非空字段，仅用 `fallback` 补齐为 `None` 的字段。
    #[must_use]
    pub fn merge_fallback(self, fallback: Self) -> Self {
        Self {
            country: self.country.or(fallback.country),
            region: self.region.or(fallback.region),
            asn: self.asn.or(fallback.asn),
        }
    }
}

#[derive(Deserialize)]
struct Record<'a> {
    #[serde(borrow, default)]
    country: Option<Named<'a>>,
    #[serde(borrow, default)]
    subdivisions: Option<Vec<Named<'a>>>,
    #[serde(default)]
    autonomous_system_number: Option<u32>,
    #[serde(default)]
    traits: Option<Traits>,
}

#[derive(Deserialize)]
struct Named<'a> {
    #[serde(borrow, default)]
    iso_code: Option<&'a str>,
}

#[derive(Deserialize)]
struct Traits {
    #[serde(default)]
    autonomous_system_number: Option<u32>,
}

impl Record<'_> {
    fn into_info(self) -> IpInfo {
        let code =
            |named: Option<&Named<'_>>| named.and_then(|named| named.iso_code).map(str::to_owned);
        IpInfo {
            country: code(self.country.as_ref()),
            region: code(self.subdivisions.as_deref().and_then(<[_]>::first)),
            asn: self.autonomous_system_number.or(self
                .traits
                .and_then(|traits| traits.autonomous_system_number)),
        }
    }
}

pub(crate) type Mmdb = Reader<Vec<u8>>;

/// 当前在用的 MMDB。后台更新整份替换，查询中的调用拿到的始终是一份完整的库。
pub struct IpDatabase {
    current: ArcSwap<Mmdb>,
}

impl IpDatabase {
    pub(crate) fn new(reader: Mmdb) -> Self {
        Self {
            current: ArcSwap::from_pointee(reader),
        }
    }

    /// 查不到这个地址时返回 `Ok(None)`；记录无法解码返回 [`IpError::Lookup`]。
    pub fn lookup(&self, ip: IpAddr) -> Result<Option<IpInfo>, IpError> {
        let reader = self.current.load();
        let found = reader.lookup(ip).map_err(lookup_error)?;
        let record: Option<Record<'_>> = found.decode().map_err(lookup_error)?;
        Ok(record.map(Record::into_info))
    }

    /// 当前库的 `database_type`，例如 `GeoLite2-Country`。
    pub fn database_type(&self) -> String {
        self.current.load().metadata().database_type.clone()
    }

    /// 当前库的构建时刻，Unix 秒。
    pub fn build_epoch(&self) -> u64 {
        self.current.load().metadata().build_epoch
    }

    #[cfg(feature = "client-meta-update")]
    pub(crate) fn replace(&self, reader: Mmdb) {
        self.current.store(std::sync::Arc::new(reader));
    }
}

fn lookup_error(error: maxminddb::MaxMindDbError) -> IpError {
    IpError::Lookup(error.to_string())
}

/// 读入并解析文件头；错误只写路径与类别，不带文件内容。
pub(crate) fn open(path: &Path) -> Result<Mmdb, String> {
    let bytes = std::fs::read(path).map_err(|error| {
        format!(
            "client_meta.ip.database {} could not be read: {error}",
            path.display()
        )
    })?;
    parse(bytes).map_err(|error| {
        format!(
            "client_meta.ip.database {} is not a MaxMind DB file: {error}",
            path.display()
        )
    })
}

pub(crate) fn parse(bytes: Vec<u8>) -> Result<Mmdb, maxminddb::MaxMindDbError> {
    Reader::from_source(bytes)
}
