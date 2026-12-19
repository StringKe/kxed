use super::super::xml::Node;

/// 托管证书的 HTTP 验证令牌由谁提供。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValidationTokenHost {
    /// 域名已指向 CloudFront，由 CloudFront 自动回应验证请求。
    CloudFront,
    /// 由应用自己在 `RedirectFrom` 路径上提供令牌。
    SelfHosted,
}

impl ValidationTokenHost {
    pub(in crate::cloudfront) fn as_str(self) -> &'static str {
        match self {
            Self::CloudFront => "cloudfront",
            Self::SelfHosted => "self-hosted",
        }
    }

    pub(in crate::cloudfront) fn parse(raw: &str) -> Option<Self> {
        match raw {
            "cloudfront" => Some(Self::CloudFront),
            "self-hosted" => Some(Self::SelfHosted),
            _ => None,
        }
    }
}

/// 为租户申请 CloudFront 托管证书。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedCertificateRequest {
    pub primary_domain: String,
    pub validation_token_host: ValidationTokenHost,
}

/// 托管证书的签发进度与 HTTP 验证令牌。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ManagedCertificateDetails {
    pub certificate_arn: Option<String>,
    /// `pending-validation`、`issued`、`failed`、`validation-timed-out` 等。
    pub status: String,
    pub validation_token_host: Option<ValidationTokenHost>,
    pub validation_tokens: Vec<ValidationToken>,
}

impl ManagedCertificateDetails {
    pub fn is_issued(&self) -> bool {
        self.status == "issued"
    }

    pub(in crate::cloudfront) fn from_node(node: &Node) -> Self {
        Self {
            certificate_arn: node.text_of("CertificateArn").filter(|v| !v.is_empty()),
            status: node.text_of("CertificateStatus").unwrap_or_default(),
            validation_token_host: node
                .text_of("ValidationTokenHost")
                .and_then(|raw| ValidationTokenHost::parse(&raw)),
            validation_tokens: node
                .child("ValidationTokenDetails")
                .map(|details| {
                    details
                        .children("ValidationTokenDetail")
                        .filter_map(|item| {
                            Some(ValidationToken {
                                domain: item.text_of("Domain")?,
                                redirect_from: item.text_of("RedirectFrom"),
                                redirect_to: item.text_of("RedirectTo"),
                            })
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }
}

/// 自行提供验证令牌时，把 `redirect_from` 路径重定向到 `redirect_to`。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ValidationToken {
    pub domain: String,
    pub redirect_from: Option<String>,
    pub redirect_to: Option<String>,
}
