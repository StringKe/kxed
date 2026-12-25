//! CDN 边缘地理/ASN 头解析（Cloudflare / CloudFront）与 MMDB 缺失字段自动回退。

use std::net::IpAddr;

use kxed_core::http::HeaderMap;

use super::{IpDatabase, IpError, IpInfo};

/// CDN 边缘地理头的来源平台。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum EdgeGeoOrigin {
    Cloudflare,
    CloudFront,
}

impl EdgeGeoOrigin {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cloudflare => "cloudflare",
            Self::CloudFront => "cloudfront",
        }
    }
}

/// 解析 Cloudflare 或 CloudFront 注入的边缘地理/ASN 头；未命中任何有效字段时返回 `None`。
/// 仅应在受信任 CDN / 反代链路之后调用，防止直连客户端伪造地理头。
pub fn parse_edge_geo_headers(headers: &HeaderMap) -> Option<(IpInfo, EdgeGeoOrigin)> {
    let cf_country = header_country(headers, "cf-ipcountry");
    let cf_region =
        header_region(headers, "cf-region-code").or_else(|| header_region(headers, "cf-region"));
    let cf_asn = header_asn(headers, "cf-asn");
    if cf_country.is_some() || cf_region.is_some() || cf_asn.is_some() {
        return Some((
            IpInfo {
                country: cf_country,
                region: cf_region,
                asn: cf_asn,
            },
            EdgeGeoOrigin::Cloudflare,
        ));
    }

    let cfr_country = header_country(headers, "cloudfront-viewer-country");
    let cfr_region = header_region(headers, "cloudfront-viewer-country-region");
    let cfr_asn = header_asn(headers, "cloudfront-viewer-asn");
    if cfr_country.is_some() || cfr_region.is_some() || cfr_asn.is_some() {
        return Some((
            IpInfo {
                country: cfr_country,
                region: cfr_region,
                asn: cfr_asn,
            },
            EdgeGeoOrigin::CloudFront,
        ));
    }

    None
}

/// 优先读取 CloudFront / Cloudflare 边缘头，缺失字段自动回退查询离线 MMDB。
pub fn resolve_ip_info_with_edge_headers(
    headers: &HeaderMap,
    db: Option<&IpDatabase>,
    ip: Option<IpAddr>,
) -> Result<Option<IpInfo>, IpError> {
    let edge = parse_edge_geo_headers(headers).map(|(info, _)| info);
    let needs_fallback = match &edge {
        None => true,
        Some(info) => info.country.is_none() || info.region.is_none() || info.asn.is_none(),
    };
    let fallback = if needs_fallback {
        match (db, ip) {
            (Some(database), Some(addr)) => database.lookup(addr)?,
            _ => None,
        }
    } else {
        None
    };

    Ok(match (edge, fallback) {
        (Some(primary), Some(fb)) => Some(primary.merge_fallback(fb)),
        (Some(primary), None) => Some(primary),
        (None, Some(fb)) => Some(fb),
        (None, None) => None,
    })
}

fn header_str<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

fn header_country(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = header_str(headers, name)?;
    if raw.len() != 2 || !raw.bytes().all(|b| b.is_ascii_alphabetic()) {
        return None;
    }
    let upper = raw.to_ascii_uppercase();
    // Cloudflare 用 XX 表示未知国家、T1 表示 Tor 出口，不视为真实国家代码。
    if matches!(upper.as_str(), "XX" | "T1") {
        return None;
    }
    Some(upper)
}

fn header_region(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = header_str(headers, name)?;
    if raw.len() > 64 {
        return None;
    }
    Some(raw.to_owned())
}

fn header_asn(headers: &HeaderMap, name: &str) -> Option<u32> {
    let raw = header_str(headers, name)?;
    let digits = raw
        .strip_prefix("AS")
        .or_else(|| raw.strip_prefix("as"))
        .unwrap_or(raw);
    digits.parse::<u32>().ok().filter(|asn| *asn > 0)
}

#[cfg(test)]
mod tests {
    use kxed_core::http::HeaderValue;

    use super::*;

    #[test]
    fn cloudflare_and_cloudfront_edge_headers_parse_and_ignore_placeholders() {
        let mut cf = HeaderMap::new();
        cf.insert("cf-ipcountry", HeaderValue::from_static("in"));
        cf.insert("cf-region-code", HeaderValue::from_static("KA"));
        cf.insert("cf-asn", HeaderValue::from_static("AS13335"));
        let (info, origin) = parse_edge_geo_headers(&cf).unwrap();
        assert_eq!(origin, EdgeGeoOrigin::Cloudflare);
        assert_eq!(info.country.as_deref(), Some("IN"));
        assert_eq!(info.region.as_deref(), Some("KA"));
        assert_eq!(info.asn, Some(13335));

        let mut placeholder = HeaderMap::new();
        placeholder.insert("cf-ipcountry", HeaderValue::from_static("XX"));
        placeholder.insert("cloudfront-viewer-country", HeaderValue::from_static("ae"));
        placeholder.insert(
            "cloudfront-viewer-country-region",
            HeaderValue::from_static("DU"),
        );
        placeholder.insert("cloudfront-viewer-asn", HeaderValue::from_static("5384"));
        let (info, origin) = parse_edge_geo_headers(&placeholder).unwrap();
        assert_eq!(origin, EdgeGeoOrigin::CloudFront);
        assert_eq!(info.country.as_deref(), Some("AE"));
        assert_eq!(info.region.as_deref(), Some("DU"));
        assert_eq!(info.asn, Some(5384));
    }

    #[test]
    fn ip_info_merge_fallback_keeps_edge_values_and_fills_missing_fields() {
        let edge = IpInfo {
            country: Some("US".to_owned()),
            region: None,
            asn: None,
        };
        let mmdb = IpInfo {
            country: Some("CA".to_owned()),
            region: Some("ON".to_owned()),
            asn: Some(15169),
        };
        let merged = edge.merge_fallback(mmdb);
        assert_eq!(merged.country.as_deref(), Some("US"));
        assert_eq!(merged.region.as_deref(), Some("ON"));
        assert_eq!(merged.asn, Some(15169));
    }
}
