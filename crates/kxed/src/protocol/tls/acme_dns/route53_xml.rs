use super::normalize_domain;

const ROUTE53_XMLNS: &str = "https://route53.amazonaws.com/doc/2013-04-01/";

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct HostedZoneEntry {
    pub(super) id: String,
    pub(super) name: String,
    pub(super) private_zone: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ResourceRecordSetEntry {
    pub(super) name: String,
    pub(super) record_type: String,
    pub(super) ttl: Option<u32>,
    pub(super) values: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct ChangeInfo {
    pub(super) id: String,
    pub(super) status: String,
}

pub(super) fn build_change_txt_xml(
    action: &str,
    fqdn: &str,
    ttl: u32,
    values: &[String],
) -> String {
    let fqdn_dot = ensure_trailing_dot(fqdn);
    let mut records = String::new();
    for value in values {
        let quoted = quote_txt_value(value);
        let escaped = xml_escape(&quoted);
        records.push_str("<ResourceRecord><Value>");
        records.push_str(&escaped);
        records.push_str("</Value></ResourceRecord>");
    }
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <ChangeResourceRecordSetsRequest xmlns=\"{ROUTE53_XMLNS}\">\
         <ChangeBatch><Changes><Change>\
         <Action>{action}</Action>\
         <ResourceRecordSet>\
         <Name>{}</Name>\
         <Type>TXT</Type>\
         <TTL>{ttl}</TTL>\
         <ResourceRecords>{records}</ResourceRecords>\
         </ResourceRecordSet>\
         </Change></Changes></ChangeBatch>\
         </ChangeResourceRecordSetsRequest>",
        xml_escape(&fqdn_dot),
    )
}

pub(super) fn parse_hosted_zones(xml: &str) -> Vec<HostedZoneEntry> {
    extract_blocks(xml, "HostedZone")
        .into_iter()
        .filter_map(|block| {
            let raw_id = extract_tag(block, "Id")?;
            let id = strip_id_prefix(&xml_unescape(raw_id), "/hostedzone/");
            let raw_name = extract_tag(block, "Name")?;
            let name = normalize_domain(&xml_unescape(raw_name));
            let private_zone = extract_tag(block, "PrivateZone")
                .is_some_and(|v| v.trim().eq_ignore_ascii_case("true"));
            if id.is_empty() || name.is_empty() {
                return None;
            }
            Some(HostedZoneEntry {
                id,
                name,
                private_zone,
            })
        })
        .collect()
}

pub(super) fn parse_resource_record_sets(xml: &str) -> Vec<ResourceRecordSetEntry> {
    extract_blocks(xml, "ResourceRecordSet")
        .into_iter()
        .filter_map(|block| {
            let name = normalize_domain(&xml_unescape(extract_tag(block, "Name")?));
            let record_type = xml_unescape(extract_tag(block, "Type")?).to_ascii_uppercase();
            let ttl = extract_tag(block, "TTL").and_then(|s| s.trim().parse::<u32>().ok());
            let values = extract_blocks(block, "Value")
                .into_iter()
                .map(xml_unescape)
                .collect();
            Some(ResourceRecordSetEntry {
                name,
                record_type,
                ttl,
                values,
            })
        })
        .collect()
}

pub(super) fn parse_change_info(xml: &str) -> Result<ChangeInfo, String> {
    let block = extract_tag(xml, "ChangeInfo").unwrap_or(xml);
    let raw_id = extract_tag(block, "Id")
        .ok_or_else(|| "Route53 response missing ChangeInfo/Id".to_owned())?;
    let status = extract_tag(block, "Status")
        .ok_or_else(|| "Route53 response missing ChangeInfo/Status".to_owned())?;
    Ok(ChangeInfo {
        id: strip_id_prefix(&xml_unescape(raw_id), "/change/"),
        status: xml_unescape(status).trim().to_ascii_uppercase(),
    })
}

pub(super) fn parse_error_message(xml: &str) -> String {
    let code = extract_tag(xml, "Code").map(xml_unescape);
    let message = extract_tag(xml, "Message").map(xml_unescape);
    match (code, message) {
        (Some(c), Some(m)) => format!("{c}: {m}"),
        (None, Some(m)) => m,
        (Some(c), None) => c,
        (None, None) => "unknown Route53 error".to_owned(),
    }
}

pub(super) fn unquote_txt_value(raw: &str) -> String {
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

pub(super) fn quote_txt_value(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if matches!(ch, '"' | '\\') {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    if escaped.is_empty() {
        return "\"\"".to_owned();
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
    if !current.is_empty() {
        chunks.push(format!("\"{current}\""));
    }
    chunks.join(" ")
}

pub(super) fn ensure_trailing_dot(name: &str) -> String {
    let normalized = normalize_domain(name);
    format!("{normalized}.")
}

pub(super) fn strip_id_prefix(raw: &str, prefix: &str) -> String {
    raw.trim()
        .strip_prefix(prefix)
        .unwrap_or(raw.trim())
        .to_owned()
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
