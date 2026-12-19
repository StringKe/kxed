use super::api::{backoff, escape_path, missing, Call};
use super::error::{CloudFrontError, CloudFrontErrorKind as Kind};
use super::model::{
    invalidation_xml, CloudFrontETag, ConnectionGroup, Invalidation, ManagedCertificateDetails,
    Tenant, TenantSpec, TenantUpdate,
};
use super::CloudFrontClient;
use reqwest::Method;
use std::time::{Duration, Instant};

const STALE_ETAG_RETRIES: u32 = 3;

impl CloudFrontClient {
    /// 在多租户分配下新建租户。
    pub async fn create_tenant(
        &self,
        spec: &TenantSpec,
    ) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
        let reply = self
            .call(Call {
                method: Method::POST,
                path: "/distribution-tenant",
                query: &[],
                if_match: None,
                body: Some(spec.to_xml()),
                op: "CreateDistributionTenant",
            })
            .await?;
        tenant_reply("CreateDistributionTenant", &reply)
    }

    /// 按 ID、名称或 ARN 读取租户与当前 `ETag`。
    pub async fn get_tenant(&self, id: &str) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
        let path = format!("/distribution-tenant/{}", escape_path(id));
        let reply = self
            .call(Call {
                method: Method::GET,
                path: &path,
                query: &[],
                if_match: None,
                body: None,
                op: "GetDistributionTenant",
            })
            .await?;
        tenant_reply("GetDistributionTenant", &reply)
    }

    /// 按域名查租户；没有挂这个域名的租户时返回 `None`。
    pub async fn get_tenant_by_domain(
        &self,
        domain: &str,
    ) -> Result<Option<(Tenant, CloudFrontETag)>, CloudFrontError> {
        let result = self
            .call(Call {
                method: Method::GET,
                path: "/distribution-tenant",
                query: &[("domain", domain)],
                if_match: None,
                body: None,
                op: "GetDistributionTenantByDomain",
            })
            .await;
        match result {
            Ok(reply) => tenant_reply("GetDistributionTenantByDomain", &reply).map(Some),
            Err(error) if error.kind() == Kind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// 按 `current` 与 `etag` 改租户；`ETag` 过期时返回 `cloudfront_conflict`，`is_stale_etag()` 为真，重读后再改。
    pub async fn update_tenant(
        &self,
        current: &Tenant,
        etag: &CloudFrontETag,
        update: &TenantUpdate,
    ) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
        let path = format!("/distribution-tenant/{}", escape_path(&current.id));
        let reply = self
            .call(Call {
                method: Method::PUT,
                path: &path,
                query: &[],
                if_match: Some(&etag.0),
                body: Some(update.to_xml(current)),
                op: "UpdateDistributionTenant",
            })
            .await?;
        tenant_reply("UpdateDistributionTenant", &reply)
    }

    /// 读最新版本再改，`ETag` 过期时重读重试；切换产物版本时用它改租户参数。
    pub async fn modify_tenant(
        &self,
        id: &str,
        update: &TenantUpdate,
    ) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
        let mut attempt = 0;
        loop {
            let (current, etag) = self.get_tenant(id).await?;
            match self.update_tenant(&current, &etag, update).await {
                Err(error) if error.is_stale_etag() && attempt < STALE_ETAG_RETRIES => {
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    /// 只改参数里给出的键，其余参数保持不变。
    pub async fn set_tenant_parameters(
        &self,
        id: &str,
        parameters: &[(&str, &str)],
    ) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
        let mut attempt = 0;
        loop {
            let (current, etag) = self.get_tenant(id).await?;
            let mut merged = current.parameters.clone();
            for (name, value) in parameters {
                match merged.iter_mut().find(|(key, _)| key == name) {
                    Some(slot) => slot.1 = (*value).to_owned(),
                    None => merged.push(((*name).to_owned(), (*value).to_owned())),
                }
            }
            let update = TenantUpdate::default().parameters(merged);
            match self.update_tenant(&current, &etag, &update).await {
                Err(error) if error.is_stale_etag() && attempt < STALE_ETAG_RETRIES => {
                    attempt += 1;
                }
                other => return other,
            }
        }
    }

    /// 删除已停用的租户；未停用时返回 `cloudfront_conflict`（`ResourceNotDisabled`）。
    pub async fn delete_tenant(
        &self,
        id: &str,
        etag: &CloudFrontETag,
    ) -> Result<(), CloudFrontError> {
        let path = format!("/distribution-tenant/{}", escape_path(id));
        self.call(Call {
            method: Method::DELETE,
            path: &path,
            query: &[],
            if_match: Some(&etag.0),
            body: None,
            op: "DeleteDistributionTenant",
        })
        .await
        .map(|_| ())
    }

    /// 先停用、等部署完成，再删除；租户已不存在时直接返回。
    pub async fn disable_and_delete_tenant(
        &self,
        id: &str,
        timeout: Duration,
    ) -> Result<(), CloudFrontError> {
        let (current, etag) = match self.get_tenant(id).await {
            Ok(found) => found,
            Err(error) if error.kind() == Kind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        if current.enabled {
            self.update_tenant(&current, &etag, &TenantUpdate::default().enabled(false))
                .await?;
        }
        let (_, etag) = self.wait_tenant_deployed(id, timeout).await?;
        self.delete_tenant(id, &etag).await
    }

    /// 轮询到租户 `Deployed`，返回此时的租户与 `ETag`。
    pub async fn wait_tenant_deployed(
        &self,
        id: &str,
        timeout: Duration,
    ) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
        let deadline = Instant::now() + timeout;
        let mut step = 0;
        loop {
            let (tenant, etag) = self.get_tenant(id).await?;
            if tenant.is_deployed() {
                return Ok((tenant, etag));
            }
            self.pause(&mut step, deadline, "tenant deployment").await?;
        }
    }

    /// 读取租户托管证书的签发状态与验证令牌。
    pub async fn get_managed_certificate(
        &self,
        tenant: &str,
    ) -> Result<ManagedCertificateDetails, CloudFrontError> {
        let path = format!("/managed-certificate/{}", escape_path(tenant));
        let reply = self
            .call(Call {
                method: Method::GET,
                path: &path,
                query: &[],
                if_match: None,
                body: None,
                op: "GetManagedCertificateDetails",
            })
            .await?;
        Ok(ManagedCertificateDetails::from_node(&reply.node()?))
    }

    /// 读取连接组，`routing_endpoint` 是 DNS 记录要指向的地址。
    pub async fn get_connection_group(
        &self,
        id: &str,
    ) -> Result<(ConnectionGroup, CloudFrontETag), CloudFrontError> {
        let path = format!("/connection-group/{}", escape_path(id));
        let reply = self
            .call(Call {
                method: Method::GET,
                path: &path,
                query: &[],
                if_match: None,
                body: None,
                op: "GetConnectionGroup",
            })
            .await?;
        let group = ConnectionGroup::from_node(&reply.node()?)
            .ok_or_else(|| missing("GetConnectionGroup", "ConnectionGroup/Id"))?;
        Ok((group, etag_of("GetConnectionGroup", &reply)?))
    }

    /// 清租户缓存；`caller_reference` 是幂等键，同一个值重复提交只建一次。
    pub async fn create_tenant_invalidation(
        &self,
        tenant_id: &str,
        paths: &[String],
        caller_reference: &str,
    ) -> Result<Invalidation, CloudFrontError> {
        if paths.is_empty() {
            return Err(CloudFrontError::new(
                Kind::Invalid,
                "an invalidation needs at least one path",
            ));
        }
        let path = format!(
            "/distribution-tenant/{}/invalidation",
            escape_path(tenant_id)
        );
        let reply = self
            .call(Call {
                method: Method::POST,
                path: &path,
                query: &[],
                if_match: None,
                body: Some(invalidation_xml(paths, caller_reference)),
                op: "CreateInvalidationForDistributionTenant",
            })
            .await?;
        Invalidation::from_node(&reply.node()?)
            .ok_or_else(|| missing("CreateInvalidationForDistributionTenant", "Invalidation/Id"))
    }

    pub async fn get_tenant_invalidation(
        &self,
        tenant_id: &str,
        invalidation_id: &str,
    ) -> Result<Invalidation, CloudFrontError> {
        let path = format!(
            "/distribution-tenant/{}/invalidation/{}",
            escape_path(tenant_id),
            escape_path(invalidation_id)
        );
        let reply = self
            .call(Call {
                method: Method::GET,
                path: &path,
                query: &[],
                if_match: None,
                body: None,
                op: "GetInvalidationForDistributionTenant",
            })
            .await?;
        Invalidation::from_node(&reply.node()?)
            .ok_or_else(|| missing("GetInvalidationForDistributionTenant", "Invalidation/Id"))
    }

    /// 轮询到清缓存 `Completed`。
    pub async fn wait_invalidation(
        &self,
        tenant_id: &str,
        invalidation_id: &str,
        timeout: Duration,
    ) -> Result<Invalidation, CloudFrontError> {
        let deadline = Instant::now() + timeout;
        let mut step = 0;
        loop {
            let invalidation = self
                .get_tenant_invalidation(tenant_id, invalidation_id)
                .await?;
            if invalidation.is_completed() {
                return Ok(invalidation);
            }
            self.pause(&mut step, deadline, "invalidation").await?;
        }
    }

    async fn pause(
        &self,
        step: &mut u32,
        deadline: Instant,
        what: &str,
    ) -> Result<(), CloudFrontError> {
        let now = Instant::now();
        if now >= deadline {
            return Err(CloudFrontError::new(
                Kind::Timeout,
                format!("CloudFront {what} did not finish before the deadline"),
            ));
        }
        let wait = backoff(*step, self.poll_interval, self.poll_interval * 8);
        *step += 1;
        tokio::time::sleep(wait.min(deadline - now)).await;
        Ok(())
    }
}

fn tenant_reply(
    op: &str,
    reply: &super::api::Reply,
) -> Result<(Tenant, CloudFrontETag), CloudFrontError> {
    let tenant =
        Tenant::from_node(&reply.node()?).ok_or_else(|| missing(op, "DistributionTenant/Id"))?;
    Ok((tenant, etag_of(op, reply)?))
}

fn etag_of(op: &str, reply: &super::api::Reply) -> Result<CloudFrontETag, CloudFrontError> {
    reply
        .etag
        .clone()
        .map(CloudFrontETag)
        .ok_or_else(|| missing(op, "ETag header"))
}
