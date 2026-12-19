use super::super::record::{normalize_name, validate_name};
use super::super::{DnsDeleteOutcome, DnsError, DnsOwner, DnsRecordKey};
use super::xml::{unquote_txt, Change, Rrset};
use super::{marker_name, marker_rrset, Route53Dns};

impl Route53Dns {
    pub(crate) async fn delete(
        &self,
        key: &DnsRecordKey,
        owner: &DnsOwner,
    ) -> Result<DnsDeleteOutcome, DnsError> {
        let name = validate_name(&key.name)?;
        let zone = self.resolve_zone(key.zone.as_deref(), &name).await?;
        let type_str = key.record_type.as_str();
        let current = self
            .list_name(&zone, &name, Some(type_str))
            .await?
            .into_iter()
            .next();
        let marker = self.read_marker(&zone, &name, type_str).await?;
        let owns_marker = marker.as_deref() == Some(owner.as_str());
        let marker_rrset = marker_rrset(&name, type_str, owner.as_str());
        let Some(cur) = current else {
            if owns_marker {
                self.change(
                    &zone,
                    &[Change {
                        action: "DELETE",
                        rrset: &marker_rrset,
                    }],
                )
                .await?;
            }
            return Ok(DnsDeleteOutcome::Absent);
        };
        if let Some(values) = &key.only_values {
            let remaining: Vec<String> = cur
                .values
                .iter()
                .filter(|v| !values.contains(&unquote_txt(v)))
                .cloned()
                .collect();
            if remaining.len() == cur.values.len() {
                return Ok(DnsDeleteOutcome::Absent);
            }
            if remaining.is_empty() {
                let mut changes = vec![Change {
                    action: "DELETE",
                    rrset: &cur,
                }];
                if owns_marker {
                    changes.push(Change {
                        action: "DELETE",
                        rrset: &marker_rrset,
                    });
                }
                self.change(&zone, &changes).await?;
            } else {
                let rest = Rrset {
                    values: remaining,
                    ..cur.clone()
                };
                self.change(
                    &zone,
                    &[Change {
                        action: "UPSERT",
                        rrset: &rest,
                    }],
                )
                .await?;
            }
            return Ok(DnsDeleteOutcome::Deleted);
        }
        if !owns_marker {
            return Err(DnsError::Conflict(format!(
                "{name} {type_str} is not owned by {}",
                owner.as_str()
            )));
        }
        self.change(
            &zone,
            &[
                Change {
                    action: "DELETE",
                    rrset: &cur,
                },
                Change {
                    action: "DELETE",
                    rrset: &marker_rrset,
                },
            ],
        )
        .await?;
        Ok(DnsDeleteOutcome::Deleted)
    }

    pub(crate) async fn find_cname(
        &self,
        name: &str,
        zone: Option<&str>,
    ) -> Result<Option<String>, DnsError> {
        let name = validate_name(name)?;
        let zone = self.resolve_zone(zone, &name).await?;
        Ok(self
            .list_name(&zone, &name, Some("CNAME"))
            .await?
            .into_iter()
            .next()
            .and_then(|r| r.values.into_iter().next())
            .map(|v| normalize_name(&v))
            .filter(|v| !v.is_empty()))
    }

    pub(super) async fn read_marker(
        &self,
        zone: &str,
        name: &str,
        type_str: &str,
    ) -> Result<Option<String>, DnsError> {
        let marker = marker_name(name, type_str);
        Ok(self
            .list_name(zone, &marker, Some("TXT"))
            .await?
            .into_iter()
            .next()
            .and_then(|r| r.values.into_iter().next())
            .map(|v| unquote_txt(&v)))
    }
}
