use super::super::xml;
use super::{ManagedCertificateDetails, Tenant, TenantDomain, TenantSpec, TenantUpdate};

/// 按真实 AWS `GetDistributionTenant` 响应形状构造（Domains / Parameters 子项均为 `<member>`）。
#[test]
fn parses_aws_get_distribution_tenant_member_lists() {
    let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<DistributionTenant xmlns="http://cloudfront.amazonaws.com/doc/2020-05-31/">
  <Id>dt_3Ni1zseNCFNP9Rc32nTgYnSkn84</Id>
  <DistributionId>E1234567890</DistributionId>
  <Name>kxed-test</Name>
  <Arn>arn:aws:cloudfront::123456789012:distribution-tenant/dt_3Ni1zseNCFNP9Rc32nTgYnSkn84</Arn>
  <Domains>
    <member>
      <Domain>kxed-test.gworkspace.one</Domain>
      <Status>active</Status>
    </member>
    <member>
      <Domain>www.kxed-test.gworkspace.one</Domain>
      <Status>inactive</Status>
    </member>
  </Domains>
  <Parameters>
    <member>
      <Name>website_code</Name>
      <Value>w1</Value>
    </member>
    <member>
      <Name>release_code</Name>
      <Value>r1</Value>
    </member>
  </Parameters>
  <ConnectionGroupId>cg_1</ConnectionGroupId>
  <Customizations>
    <Certificate>
      <Arn>arn:aws:acm:us-east-1:123456789012:certificate/cert-1</Arn>
    </Certificate>
  </Customizations>
  <Enabled>true</Enabled>
  <Status>Deployed</Status>
</DistributionTenant>"#;

    let tenant = Tenant::from_node(&xml::parse(body).unwrap()).unwrap();
    assert_eq!(tenant.id, "dt_3Ni1zseNCFNP9Rc32nTgYnSkn84");
    assert_eq!(
        tenant.domains,
        vec![
            TenantDomain {
                domain: "kxed-test.gworkspace.one".to_owned(),
                status: "active".to_owned(),
            },
            TenantDomain {
                domain: "www.kxed-test.gworkspace.one".to_owned(),
                status: "inactive".to_owned(),
            },
        ]
    );
    assert_eq!(
        tenant.parameters,
        vec![
            ("website_code".to_owned(), "w1".to_owned()),
            ("release_code".to_owned(), "r1".to_owned()),
        ]
    );
    assert_eq!(
        tenant.certificate_arn.as_deref(),
        Some("arn:aws:acm:us-east-1:123456789012:certificate/cert-1")
    );
}

#[test]
fn parses_single_and_empty_member_lists() {
    let single = r#"<DistributionTenant>
  <Id>dt_single</Id>
  <Domains><member><Domain>only.example.com</Domain><Status>active</Status></member></Domains>
  <Parameters><member><Name>k</Name><Value>v</Value></member></Parameters>
  <Enabled>true</Enabled>
  <Status>Deployed</Status>
</DistributionTenant>"#;
    let tenant = Tenant::from_node(&xml::parse(single).unwrap()).unwrap();
    assert_eq!(tenant.domains.len(), 1);
    assert_eq!(tenant.domains[0].domain, "only.example.com");
    assert_eq!(tenant.parameters, vec![("k".to_owned(), "v".to_owned())]);

    let empty = r#"<DistributionTenant>
  <Id>dt_empty</Id>
  <Domains/>
  <Parameters></Parameters>
  <Enabled>false</Enabled>
  <Status>Deployed</Status>
</DistributionTenant>"#;
    let tenant = Tenant::from_node(&xml::parse(empty).unwrap()).unwrap();
    assert!(tenant.domains.is_empty());
    assert!(tenant.parameters.is_empty());
}

#[test]
fn serializes_create_and_update_domains_and_parameters_as_member() {
    let spec = TenantSpec::new("EDIST", "site-a", ["a.example.com", "b.example.com"])
        .with_parameter("website_code", "w1")
        .with_parameter("release_code", "r1")
        .with_tag("owner", "gw-websites");
    let created = spec.to_xml();
    assert!(
        created.contains(
            "<Domains><member><Domain>a.example.com</Domain></member><member><Domain>b.example.com</Domain></member></Domains>"
        ),
        "{created}"
    );
    assert!(
        created.contains(
            "<Parameters><member><Name>website_code</Name><Value>w1</Value></member><member><Name>release_code</Name><Value>r1</Value></member></Parameters>"
        ),
        "{created}"
    );
    assert!(
        created.contains(
            "<Tags><Items><Tag><Key>owner</Key><Value>gw-websites</Value></Tag></Items></Tags>"
        ),
        "Tags.Items 仍按 AWS TagList 的 locationName=Tag 输出: {created}"
    );

    let current = Tenant {
        id: "dt_1".to_owned(),
        arn: String::new(),
        name: "site-a".to_owned(),
        distribution_id: "EDIST".to_owned(),
        connection_group_id: Some("cg-1".to_owned()),
        domains: vec![TenantDomain {
            domain: "kxed-test.gworkspace.one".to_owned(),
            status: "active".to_owned(),
        }],
        parameters: vec![("release_code".to_owned(), "r1".to_owned())],
        enabled: true,
        status: "Deployed".to_owned(),
        certificate_arn: Some("arn:aws:acm:us-east-1:1:certificate/c".to_owned()),
    };
    let updated = TenantUpdate::default()
        .parameters([("release_code", "r2"), ("env", "prod")])
        .to_xml(&current);
    assert!(
        updated.contains(
            "<Domains><member><Domain>kxed-test.gworkspace.one</Domain></member></Domains>"
        ),
        "{updated}"
    );
    assert!(
        updated.contains(
            "<Parameters><member><Name>release_code</Name><Value>r2</Value></member><member><Name>env</Name><Value>prod</Value></member></Parameters>"
        ),
        "{updated}"
    );

    let empty_update = TenantUpdate::default()
        .domains(Vec::<String>::new())
        .parameters(Vec::<(String, String)>::new())
        .to_xml(&current);
    assert!(
        empty_update.contains("<Domains></Domains>"),
        "{empty_update}"
    );
    assert!(!empty_update.contains("<Parameters>"), "{empty_update}");
}

#[test]
fn parses_managed_certificate_validation_tokens_as_member() {
    let body = r#"<?xml version="1.0" encoding="UTF-8"?>
<ManagedCertificateDetails xmlns="http://cloudfront.amazonaws.com/doc/2020-05-31/">
  <CertificateArn>arn:aws:acm:us-east-1:1:certificate/c</CertificateArn>
  <CertificateStatus>pending-validation</CertificateStatus>
  <ValidationTokenHost>self-hosted</ValidationTokenHost>
  <ValidationTokenDetails>
    <member>
      <Domain>a.example.com</Domain>
      <RedirectFrom>a.example.com/.well-known/pki-validation/1.txt</RedirectFrom>
      <RedirectTo>validation.aws/1.txt</RedirectTo>
    </member>
    <member>
      <Domain>b.example.com</Domain>
      <RedirectFrom>b.example.com/.well-known/pki-validation/2.txt</RedirectFrom>
      <RedirectTo>validation.aws/2.txt</RedirectTo>
    </member>
  </ValidationTokenDetails>
</ManagedCertificateDetails>"#;

    let cert = ManagedCertificateDetails::from_node(&xml::parse(body).unwrap());
    assert_eq!(cert.validation_tokens.len(), 2);
    assert_eq!(cert.validation_tokens[0].domain, "a.example.com");
    assert_eq!(cert.validation_tokens[1].domain, "b.example.com");

    let empty = r#"<ManagedCertificateDetails>
  <CertificateStatus>issued</CertificateStatus>
  <ValidationTokenDetails/>
</ManagedCertificateDetails>"#;
    let cert = ManagedCertificateDetails::from_node(&xml::parse(empty).unwrap());
    assert!(cert.is_issued());
    assert!(cert.validation_tokens.is_empty());
}
