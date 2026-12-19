use super::super::xml::{element, Node};
use super::certificate::ManagedCertificateRequest;

/// 新建租户的完整声明；`name` 创建后不能修改。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantSpec {
    pub distribution_id: String,
    pub name: String,
    pub domains: Vec<String>,
    pub connection_group_id: Option<String>,
    pub parameters: Vec<(String, String)>,
    pub enabled: bool,
    pub managed_certificate: Option<ManagedCertificateRequest>,
    /// 域名已挂在别的分配或租户上时，是否在 DNS 指向本租户后接管；缺省拒绝。
    pub allow_domain_takeover: bool,
    pub tags: Vec<(String, String)>,
}

impl TenantSpec {
    pub fn new(
        distribution_id: impl Into<String>,
        name: impl Into<String>,
        domains: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        Self {
            distribution_id: distribution_id.into(),
            name: name.into(),
            domains: domains.into_iter().map(Into::into).collect(),
            connection_group_id: None,
            parameters: Vec::new(),
            enabled: true,
            managed_certificate: None,
            allow_domain_takeover: false,
            tags: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_connection_group(mut self, id: impl Into<String>) -> Self {
        self.connection_group_id = Some(id.into());
        self
    }

    #[must_use]
    pub fn with_parameter(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.parameters.push((name.into(), value.into()));
        self
    }

    #[must_use]
    pub fn with_managed_certificate(mut self, request: ManagedCertificateRequest) -> Self {
        self.managed_certificate = Some(request);
        self
    }

    #[must_use]
    pub fn with_tag(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.tags.push((key.into(), value.into()));
        self
    }

    #[must_use]
    pub fn disabled(mut self) -> Self {
        self.enabled = false;
        self
    }

    #[must_use]
    pub fn allow_domain_takeover(mut self) -> Self {
        self.allow_domain_takeover = true;
        self
    }

    pub(in crate::cloudfront) fn to_xml(&self) -> String {
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><CreateDistributionTenantRequest xmlns=\"{}\">",
            super::super::xml::XMLNS
        );
        if let Some(id) = &self.connection_group_id {
            element(&mut out, "ConnectionGroupId", id);
        }
        element(&mut out, "DistributionId", &self.distribution_id);
        domains_xml(&mut out, &self.domains);
        element(&mut out, "Enabled", bool_text(self.enabled));
        if let Some(cert) = &self.managed_certificate {
            certificate_xml(&mut out, cert);
        }
        element(&mut out, "Name", &self.name);
        element(
            &mut out,
            "OnDomainTakeover",
            takeover(self.allow_domain_takeover),
        );
        parameters_xml(&mut out, &self.parameters);
        if !self.tags.is_empty() {
            out.push_str("<Tags><Items>");
            for (key, value) in &self.tags {
                out.push_str("<Tag>");
                element(&mut out, "Key", key);
                element(&mut out, "Value", value);
                out.push_str("</Tag>");
            }
            out.push_str("</Items></Tags>");
        }
        out.push_str("</CreateDistributionTenantRequest>");
        out
    }
}

/// 一个域名在租户上的状态（`active`、`inactive`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TenantDomain {
    pub domain: String,
    pub status: String,
}

/// 租户当前状态；`status` 为 `Deployed` 时改动已推到全部边缘节点。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tenant {
    pub id: String,
    pub arn: String,
    pub name: String,
    pub distribution_id: String,
    pub connection_group_id: Option<String>,
    pub domains: Vec<TenantDomain>,
    pub parameters: Vec<(String, String)>,
    pub enabled: bool,
    pub status: String,
}

impl Tenant {
    pub fn is_deployed(&self) -> bool {
        self.status.eq_ignore_ascii_case("Deployed")
    }

    pub fn parameter(&self, name: &str) -> Option<&str> {
        self.parameters
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }

    pub(in crate::cloudfront) fn from_node(node: &Node) -> Option<Self> {
        Some(Self {
            id: node.text_of("Id")?,
            arn: node.text_of("Arn").unwrap_or_default(),
            name: node.text_of("Name").unwrap_or_default(),
            distribution_id: node.text_of("DistributionId").unwrap_or_default(),
            connection_group_id: node
                .text_of("ConnectionGroupId")
                .filter(|id| !id.is_empty()),
            domains: node
                .child("Domains")
                .map(|domains| {
                    domains
                        .children("DomainResult")
                        .filter_map(|item| {
                            Some(TenantDomain {
                                domain: item.text_of("Domain")?,
                                status: item.text_of("Status").unwrap_or_default(),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
            parameters: parse_parameters(node),
            enabled: node.bool_of("Enabled"),
            status: node.text_of("Status").unwrap_or_default(),
        })
    }
}

/// 改租户时提交的字段；未设置的字段沿用租户当前值，客户端整份提交以免被清空。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TenantUpdate {
    pub domains: Option<Vec<String>>,
    pub parameters: Option<Vec<(String, String)>>,
    pub enabled: Option<bool>,
    pub connection_group_id: Option<String>,
    pub managed_certificate: Option<ManagedCertificateRequest>,
    pub allow_domain_takeover: bool,
}

impl TenantUpdate {
    #[must_use]
    pub fn domains(mut self, domains: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.domains = Some(domains.into_iter().map(Into::into).collect());
        self
    }

    /// 替换全部参数。
    #[must_use]
    pub fn parameters(
        mut self,
        parameters: impl IntoIterator<Item = (impl Into<String>, impl Into<String>)>,
    ) -> Self {
        self.parameters = Some(
            parameters
                .into_iter()
                .map(|(k, v)| (k.into(), v.into()))
                .collect(),
        );
        self
    }

    #[must_use]
    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = Some(enabled);
        self
    }

    #[must_use]
    pub fn connection_group(mut self, id: impl Into<String>) -> Self {
        self.connection_group_id = Some(id.into());
        self
    }

    #[must_use]
    pub fn managed_certificate(mut self, request: ManagedCertificateRequest) -> Self {
        self.managed_certificate = Some(request);
        self
    }

    #[must_use]
    pub fn allow_domain_takeover(mut self) -> Self {
        self.allow_domain_takeover = true;
        self
    }

    pub(in crate::cloudfront) fn to_xml(&self, current: &Tenant) -> String {
        let mut out = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?><UpdateDistributionTenantRequest xmlns=\"{}\">",
            super::super::xml::XMLNS
        );
        let group = self
            .connection_group_id
            .as_ref()
            .or(current.connection_group_id.as_ref());
        if let Some(id) = group {
            element(&mut out, "ConnectionGroupId", id);
        }
        element(&mut out, "DistributionId", &current.distribution_id);
        let current_domains: Vec<String>;
        let domains = match &self.domains {
            Some(domains) => domains,
            None => {
                current_domains = current.domains.iter().map(|d| d.domain.clone()).collect();
                &current_domains
            }
        };
        domains_xml(&mut out, domains);
        element(
            &mut out,
            "Enabled",
            bool_text(self.enabled.unwrap_or(current.enabled)),
        );
        if let Some(cert) = &self.managed_certificate {
            certificate_xml(&mut out, cert);
        }
        element(
            &mut out,
            "OnDomainTakeover",
            takeover(self.allow_domain_takeover),
        );
        parameters_xml(
            &mut out,
            self.parameters.as_ref().unwrap_or(&current.parameters),
        );
        out.push_str("</UpdateDistributionTenantRequest>");
        out
    }
}

fn parse_parameters(node: &Node) -> Vec<(String, String)> {
    node.child("Parameters")
        .map(|params| {
            params
                .children("Parameter")
                .filter_map(|item| Some((item.text_of("Name")?, item.text_of("Value")?)))
                .collect()
        })
        .unwrap_or_default()
}

fn domains_xml(out: &mut String, domains: &[String]) {
    out.push_str("<Domains>");
    for domain in domains {
        out.push_str("<DomainItem>");
        element(out, "Domain", domain);
        out.push_str("</DomainItem>");
    }
    out.push_str("</Domains>");
}

fn parameters_xml(out: &mut String, parameters: &[(String, String)]) {
    if parameters.is_empty() {
        return;
    }
    out.push_str("<Parameters>");
    for (name, value) in parameters {
        out.push_str("<Parameter>");
        element(out, "Name", name);
        element(out, "Value", value);
        out.push_str("</Parameter>");
    }
    out.push_str("</Parameters>");
}

fn certificate_xml(out: &mut String, cert: &ManagedCertificateRequest) {
    out.push_str("<ManagedCertificateRequest>");
    element(out, "PrimaryDomainName", &cert.primary_domain);
    element(
        out,
        "ValidationTokenHost",
        cert.validation_token_host.as_str(),
    );
    out.push_str("</ManagedCertificateRequest>");
}

fn bool_text(value: bool) -> &'static str {
    if value {
        "true"
    } else {
        "false"
    }
}

fn takeover(allow: bool) -> &'static str {
    if allow {
        "allow"
    } else {
        "reject"
    }
}
