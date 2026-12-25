use super::super::xml::element;
use super::certificate::ManagedCertificateRequest;
use super::tenant::{
    Tenant, bool_text, certificate_xml, customizations_xml, domains_xml, parameters_xml, takeover,
};

/// 改租户时提交的字段；未设置的字段沿用租户当前值，客户端整份提交以免被清空。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TenantUpdate {
    pub domains: Option<Vec<String>>,
    pub parameters: Option<Vec<(String, String)>>,
    pub enabled: Option<bool>,
    pub connection_group_id: Option<String>,
    pub managed_certificate: Option<ManagedCertificateRequest>,
    /// 挂到租户的 ACM 证书 ARN；未设置时沿用租户当前证书。
    pub certificate_arn: Option<String>,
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

    /// 把证书挂到租户（`Customizations.Certificate.Arn`）。托管证书签发后取 [`super::ManagedCertificateDetails`] 的 ARN 调用，租户回到 `Deployed` 后 HTTPS 才用上它。
    #[must_use]
    pub fn certificate(mut self, arn: impl Into<String>) -> Self {
        self.certificate_arn = Some(arn.into());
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
        customizations_xml(
            &mut out,
            self.certificate_arn
                .as_deref()
                .or(current.certificate_arn.as_deref()),
        );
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
