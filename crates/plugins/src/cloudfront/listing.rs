use super::api::{missing, Call};
use super::error::CloudFrontError;
use super::model::{CloudFrontETag, Tenant};
use super::xml::{element, XMLNS};
use super::CloudFrontClient;
use reqwest::Method;

/// 一页租户摘要；摘要不含参数，`next_marker` 为 `None` 表示已到最后一页。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantPage {
    pub tenants: Vec<(Tenant, CloudFrontETag)>,
    pub next_marker: Option<String>,
}

/// 列租户时按分配或连接组过滤。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TenantFilter {
    pub distribution_id: Option<String>,
    pub connection_group_id: Option<String>,
}

/// CloudFront 对一个域名 DNS 指向的核验结果；`status` 为 `valid-configuration`、`invalid-configuration` 或 `unknown-configuration`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsConfigurationCheck {
    pub domain: String,
    pub status: String,
    pub reason: Option<String>,
}

impl DnsConfigurationCheck {
    pub fn is_valid(&self) -> bool {
        self.status == "valid-configuration"
    }
}

impl CloudFrontClient {
    /// 列一页租户，`marker` 传上一页的 `next_marker`。
    pub async fn list_tenants(
        &self,
        filter: &TenantFilter,
        marker: Option<&str>,
        max_items: Option<u32>,
    ) -> Result<TenantPage, CloudFrontError> {
        let mut body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListDistributionTenantsRequest xmlns=\"{XMLNS}\">"
        );
        if filter.distribution_id.is_some() || filter.connection_group_id.is_some() {
            body.push_str("<AssociationFilter>");
            if let Some(id) = &filter.connection_group_id {
                element(&mut body, "ConnectionGroupId", id);
            }
            if let Some(id) = &filter.distribution_id {
                element(&mut body, "DistributionId", id);
            }
            body.push_str("</AssociationFilter>");
        }
        if let Some(marker) = marker {
            element(&mut body, "Marker", marker);
        }
        if let Some(max) = max_items {
            element(&mut body, "MaxItems", &max.to_string());
        }
        body.push_str("</ListDistributionTenantsRequest>");
        let reply = self
            .call(Call {
                method: Method::POST,
                path: "/distribution-tenants",
                query: &[],
                if_match: None,
                body: Some(body),
                op: "ListDistributionTenants",
            })
            .await?;
        let root = reply.node()?;
        let mut tenants = Vec::new();
        if let Some(list) = root.child("DistributionTenantList") {
            for summary in list.children("DistributionTenantSummary") {
                let tenant = Tenant::from_node(summary).ok_or_else(|| {
                    missing("ListDistributionTenants", "DistributionTenantSummary/Id")
                })?;
                let etag = CloudFrontETag(summary.text_of("ETag").unwrap_or_default());
                tenants.push((tenant, etag));
            }
        }
        let next_marker = root.text_of("NextMarker").filter(|m| !m.is_empty());
        Ok(TenantPage {
            tenants,
            next_marker,
        })
    }

    /// 翻完全部页，返回全部租户摘要。
    pub async fn list_all_tenants(
        &self,
        filter: &TenantFilter,
    ) -> Result<Vec<(Tenant, CloudFrontETag)>, CloudFrontError> {
        let mut all = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let page = self.list_tenants(filter, marker.as_deref(), None).await?;
            all.extend(page.tenants);
            match page.next_marker {
                Some(next) if Some(&next) != marker.as_ref() => marker = Some(next),
                _ => return Ok(all),
            }
        }
    }

    /// 让 CloudFront 核验租户域名是否已指向连接组的 `routing_endpoint`；`domain` 为 `None` 时核验租户的全部域名。
    pub async fn verify_dns_configuration(
        &self,
        tenant: &str,
        domain: Option<&str>,
    ) -> Result<Vec<DnsConfigurationCheck>, CloudFrontError> {
        let mut body = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><VerifyDnsConfigurationRequest xmlns=\"{XMLNS}\">"
        );
        if let Some(domain) = domain {
            element(&mut body, "Domain", domain);
        }
        element(&mut body, "Identifier", tenant);
        body.push_str("</VerifyDnsConfigurationRequest>");
        let reply = self
            .call(Call {
                method: Method::POST,
                path: "/verify-dns-configuration",
                query: &[],
                if_match: None,
                body: Some(body),
                op: "VerifyDnsConfiguration",
            })
            .await?;
        let root = reply.node()?;
        Ok(root
            .child("DnsConfigurationList")
            .map(|list| {
                list.children("DnsConfiguration")
                    .filter_map(|item| {
                        Some(DnsConfigurationCheck {
                            domain: item.text_of("Domain")?,
                            status: item.text_of("Status").unwrap_or_default(),
                            reason: item.text_of("Reason").filter(|r| !r.is_empty()),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default())
    }
}
