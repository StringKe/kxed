mod certificate;
mod tenant;
mod tenant_update;
#[cfg(test)]
mod tests;

use super::xml::{element, Node};

pub use certificate::{
    ManagedCertificateDetails, ManagedCertificateRequest, ValidationToken, ValidationTokenHost,
};
pub use tenant::{Tenant, TenantDomain, TenantSpec};
pub use tenant_update::TenantUpdate;

/// 资源当前版本号，`update` 与 `delete` 用它防止覆盖他人的并发修改。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudFrontETag(pub String);

/// 连接组；`routing_endpoint` 是域名 CNAME 或别名记录要指向的地址。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConnectionGroup {
    pub id: String,
    pub name: String,
    pub routing_endpoint: String,
    pub enabled: bool,
    pub status: String,
}

impl ConnectionGroup {
    pub(in crate::cloudfront) fn from_node(node: &Node) -> Option<Self> {
        Some(Self {
            id: node.text_of("Id")?,
            name: node.text_of("Name").unwrap_or_default(),
            routing_endpoint: node.text_of("RoutingEndpoint").unwrap_or_default(),
            enabled: node.bool_of("Enabled"),
            status: node.text_of("Status").unwrap_or_default(),
        })
    }
}

/// 一次清缓存请求；`status` 为 `Completed` 时已在全部边缘节点生效。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Invalidation {
    pub id: String,
    pub status: String,
}

impl Invalidation {
    pub fn is_completed(&self) -> bool {
        self.status.eq_ignore_ascii_case("Completed")
    }

    pub(in crate::cloudfront) fn from_node(node: &Node) -> Option<Self> {
        Some(Self {
            id: node.text_of("Id")?,
            status: node.text_of("Status").unwrap_or_default(),
        })
    }
}

pub(in crate::cloudfront) fn invalidation_xml(paths: &[String], caller_reference: &str) -> String {
    let mut out = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><InvalidationBatch xmlns=\"{}\">",
        super::xml::XMLNS
    );
    element(&mut out, "CallerReference", caller_reference);
    out.push_str("<Paths><Items>");
    for path in paths {
        element(&mut out, "Path", path);
    }
    out.push_str("</Items>");
    element(&mut out, "Quantity", &paths.len().to_string());
    out.push_str("</Paths></InvalidationBatch>");
    out
}
