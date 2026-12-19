use super::super::record::normalize_name;

const XMLNS: &str = "https://route53.amazonaws.com/doc/2013-04-01/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HostedZoneEntry {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) private_zone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct AliasEntry {
    pub(super) hosted_zone_id: String,
    pub(super) dns_name: String,
    pub(super) evaluate_target_health: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Rrset {
    pub(super) name: String,
    pub(super) record_type: String,
    pub(super) ttl: Option<u32>,
    pub(super) values: Vec<String>,
    pub(super) alias: Option<AliasEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChangeInfo {
    pub(super) id: String,
    pub(super) status: String,
}

pub(super) struct Change<'a> {
    pub(super) action: &'static str,
    pub(super) rrset: &'a Rrset,
}

pub(super) fn build_change_batch(changes: &[Change<'_>]) -> String {
    let mut body = format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ChangeResourceRecordSetsRequest xmlns=\"{XMLNS}\"><ChangeBatch><Changes>"
    );
    for change in changes {
        body.push_str("<Change><Action>");
        body.push_str(change.action);
        body.push_str("</Action>");
        body.push_str(&rrset_xml(change.rrset));
        body.push_str("</Change>");
    }
    body.push_str("</Changes></ChangeBatch></ChangeResourceRecordSetsRequest>");
    body
}

fn rrset_xml(rrset: &Rrset) -> String {
    let mut xml = format!(
        "<ResourceRecordSet><Name>{}</Name><Type>{}</Type>",
        xml_escape(&ensure_trailing_dot(&rrset.name)),
        rrset.record_type
    );
    if let Some(alias) = &rrset.alias {
        xml.push_str(&format!(
            "<AliasTarget><HostedZoneId>{}</HostedZoneId><DNSName>{}</DNSName><EvaluateTargetHealth>{}</EvaluateTargetHealth></AliasTarget>",
            xml_escape(&alias.hosted_zone_id),
            xml_escape(&ensure_trailing_dot(&alias.dns_name)),
            alias.evaluate_target_health
        ));
    } else {
        xml.push_str(&format!(
            "<TTL>{}</TTL><ResourceRecords>",
            rrset.ttl.unwrap_or(300)
        ));
        for value in &rrset.values {
            xml.push_str(&format!(
                "<ResourceRecord><Value>{}</Value></ResourceRecord>",
                xml_escape(value)
            ));
        }
        xml.push_str("</ResourceRecords>");
    }
    xml.push_str("</ResourceRecordSet>");
    xml
}

pub(super) fn parse_hosted_zones(xml: &str) -> Vec<HostedZoneEntry> {
    extract_blocks(xml, "HostedZone")
        .into_iter()
        .filter_map(|block| {
            let id = strip_prefix(&xml_unescape(extract_tag(block, "Id")?), "/hostedzone/");
            let name = normalize_name(&xml_unescape(extract_tag(block, "Name")?));
            let private_zone = extract_tag(block, "PrivateZone")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
            (!id.is_empty() && !name.is_empty()).then_some(HostedZoneEntry {
                id,
                name,
                private_zone,
            })
        })
        .collect()
}

pub(super) fn parse_rrsets(xml: &str) -> Vec<Rrset> {
    extract_blocks(xml, "ResourceRecordSet")
        .into_iter()
        .filter_map(|block| {
            let name = normalize_name(&decode_octal_escapes(&xml_unescape(extract_tag(
                block, "Name",
            )?)));
            let record_type = xml_unescape(extract_tag(block, "Type")?).to_ascii_uppercase();
            let ttl = extract_tag(block, "TTL").and_then(|s| s.trim().parse::<u32>().ok());
            let values = extract_blocks(block, "Value")
                .into_iter()
                .map(xml_unescape)
                .collect();
            let alias = extract_tag(block, "AliasTarget").and_then(|alias| {
                Some(AliasEntry {
                    hosted_zone_id: xml_unescape(extract_tag(alias, "HostedZoneId")?),
                    dns_name: normalize_name(&xml_unescape(extract_tag(alias, "DNSName")?)),
                    evaluate_target_health: extract_tag(alias, "EvaluateTargetHealth")
                        .is_some_and(|v| v.trim().eq_ignore_ascii_case("true")),
                })
            });
            Some(Rrset {
                name,
                record_type,
                ttl,
                values,
                alias,
            })
        })
        .collect()
}

pub(super) fn parse_change_info(xml: &str) -> Result<ChangeInfo, String> {
    let block = extract_tag(xml, "ChangeInfo").unwrap_or(xml);
    let id = extract_tag(block, "Id").ok_or("Route53 response missing ChangeInfo/Id")?;
    let status =
        extract_tag(block, "Status").ok_or("Route53 response missing ChangeInfo/Status")?;
    Ok(ChangeInfo {
        id: strip_prefix(&xml_unescape(id), "/change/"),
        status: xml_unescape(status).trim().to_ascii_uppercase(),
    })
}

pub(super) fn parse_error(xml: &str) -> (Option<String>, String) {
    let code = extract_tag(xml, "Code").map(xml_unescape);
    let message = extract_tag(xml, "Message").map(xml_unescape);
    let text = match (&code, message) {
        (Some(c), Some(m)) => format!("{c}: {m}"),
        (None, Some(m)) => m,
        (Some(c), None) => c.clone(),
        (None, None) => "unknown Route53 error".to_owned(),
    };
    (code, text)
}

pub(super) fn unquote_txt(raw: &str) -> String {
    let trimmed = raw.trim();
    if !trimmed.starts_with('"') {
        return trimmed.to_owned();
    }
    let mut out = String::with_capacity(trimmed.len());
    let mut chars = trimmed.chars();
    let mut in_quotes = false;
    while let Some(ch) = chars.next() {
        match ch {
            '"' => in_quotes = !in_quotes,
            '\\' if in_quotes => {
                if let Some(escaped) = chars.next() {
                    out.push(escaped);
                }
            }
            other if in_quotes => out.push(other),
            _ => {}
        }
    }
    out
}

pub(super) fn quote_txt(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '"' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    let mut chunks = Vec::new();
    let mut current = String::new();
    for ch in escaped.chars() {
        if current.len() + ch.len_utf8() > 255 {
            chunks.push(format!("\"{current}\""));
            current.clear();
        }
        current.push(ch);
    }
    if !current.is_empty() || chunks.is_empty() {
        chunks.push(format!("\"{current}\""));
    }
    chunks.join(" ")
}

pub(super) fn ensure_trailing_dot(name: &str) -> String {
    format!("{}.", normalize_name(name))
}

pub(super) fn strip_prefix(raw: &str, prefix: &str) -> String {
    raw.trim()
        .strip_prefix(prefix)
        .unwrap_or(raw.trim())
        .to_owned()
}

fn decode_octal_escapes(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = bytes
            .get(i + 1..i + 4)
            .filter(|d| d.iter().all(|b| (b'0'..=b'7').contains(b)));
        match (bytes[i], octal) {
            (b'\\', Some(d)) => {
                out.push(((d[0] - b'0') << 6) | ((d[1] - b'0') << 3) | (d[2] - b'0'));
                i += 4;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn extract_tag<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    extract_blocks(xml, tag).into_iter().next()
}

fn extract_blocks<'a>(xml: &'a str, tag: &str) -> Vec<&'a str> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find(&open) {
        let after_open = &rest[start + open.len()..];
        let Some(end) = after_open.find(&close) else {
            break;
        };
        out.push(&after_open[..end]);
        rest = &after_open[end + close.len()..];
    }
    out
}

fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            other => out.push(other),
        }
    }
    out
}

fn xml_unescape(input: &str) -> String {
    input
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
