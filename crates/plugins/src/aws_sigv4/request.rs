use super::{
    AwsCredentials, AwsSigV4Body, AwsSigV4Error, AwsSigV4Headers, AwsSigV4Options, AwsSigV4Request,
    AwsSigV4Scope, sign,
};
use std::time::{SystemTime, UNIX_EPOCH};

/// 固定凭据、区域与服务的签名器，可直接签 `reqwest` 请求。
#[derive(Clone, Debug)]
pub struct AwsSigner {
    credentials: AwsCredentials,
    region: String,
    service: String,
    options: AwsSigV4Options,
}

impl AwsSigner {
    pub fn new(
        credentials: AwsCredentials,
        region: impl Into<String>,
        service: impl Into<String>,
    ) -> Self {
        Self {
            credentials,
            region: region.into(),
            service: service.into(),
            options: AwsSigV4Options::default(),
        }
    }

    pub fn with_options(mut self, options: AwsSigV4Options) -> Self {
        self.options = options;
        self
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    /// 在指定时刻签名。
    pub fn sign_at(
        &self,
        request: &AwsSigV4Request<'_>,
        unix_secs: i64,
    ) -> Result<AwsSigV4Headers, AwsSigV4Error> {
        sign(
            request,
            AwsSigV4Scope {
                region: &self.region,
                service: &self.service,
            },
            &self.credentials,
            unix_secs,
            self.options,
        )
    }

    /// 以当前时刻签名。
    pub fn sign_now(
        &self,
        request: &AwsSigV4Request<'_>,
    ) -> Result<AwsSigV4Headers, AwsSigV4Error> {
        self.sign_at(request, now_unix_secs())
    }

    /// 构造已签名的 `reqwest` 请求：附带 `headers`、签名头与请求体，发送前不要再改这些头或请求体。
    pub fn request(
        &self,
        client: &reqwest::Client,
        method: reqwest::Method,
        url: &str,
        headers: &[(&str, &str)],
        body: Vec<u8>,
    ) -> Result<reqwest::RequestBuilder, AwsSigV4Error> {
        let signed = self.sign_now(&AwsSigV4Request {
            method: method.as_str(),
            url,
            headers,
            body: AwsSigV4Body::Bytes(&body),
        })?;
        let mut builder = client.request(method, url);
        for (name, value) in headers {
            builder = builder.header(*name, *value);
        }
        for (name, value) in signed.header_pairs() {
            builder = builder.header(name, value);
        }
        if !body.is_empty() {
            builder = builder.body(body);
        }
        Ok(builder)
    }
}

fn now_unix_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}
