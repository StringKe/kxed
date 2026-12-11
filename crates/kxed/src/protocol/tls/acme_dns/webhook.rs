use super::{Dns01Client, DnsChallengeGroup, DnsChallengeRecord};
use serde::Serialize;

impl Dns01Client {
    pub(super) async fn webhook_present_group(
        &self,
        group: &DnsChallengeGroup,
    ) -> Result<(), String> {
        let domain = group.domains.first().map(String::as_str).unwrap_or("");
        for (idx, value) in group.values.iter().enumerate() {
            if let Err(error) = self
                .webhook_call("present", domain, &group.fqdn, value)
                .await
            {
                for prev in &group.values[..idx] {
                    let _ = self
                        .webhook_call("cleanup", domain, &group.fqdn, prev)
                        .await;
                }
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) async fn webhook_cleanup_group(
        &self,
        record: &DnsChallengeRecord,
    ) -> Result<(), String> {
        let domain = record.domains.first().map(String::as_str).unwrap_or("");
        let mut first_err: Option<String> = None;
        for value in &record.values {
            if let Err(error) = self
                .webhook_call("cleanup", domain, &record.fqdn, value)
                .await
            {
                if first_err.is_none() {
                    first_err = Some(error);
                }
            }
        }
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }

    async fn webhook_call(
        &self,
        action: &str,
        domain: &str,
        fqdn: &str,
        value: &str,
    ) -> Result<(), String> {
        let url = self
            .config
            .webhook_url
            .as_deref()
            .ok_or_else(|| "ACME DNS-01 webhook_url is missing".to_owned())?;
        let payload = WebhookPayload {
            action,
            domain,
            fqdn,
            value,
        };
        let mut req = self.http.post(url).json(&payload);
        if let Some(token) = self.config.api_token.as_deref().filter(|t| !t.is_empty()) {
            req = req.bearer_auth(token);
        }
        let resp = req
            .send()
            .await
            .map_err(|error| format!("ACME DNS-01 webhook {action} request failed: {error}"))?;
        if !resp.status().is_success() {
            return Err(format!(
                "ACME DNS-01 webhook {action} failed with HTTP {}",
                resp.status().as_u16()
            ));
        }
        Ok(())
    }
}

#[derive(Serialize)]
struct WebhookPayload<'a> {
    action: &'a str,
    domain: &'a str,
    fqdn: &'a str,
    value: &'a str,
}
