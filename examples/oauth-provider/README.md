# OAuth 2.1、OIDC 1.0 与 Device Code 服务端

运行独立的 OAuth 2.1 授权服务器、OIDC 身份提供方与受保护资源端，验证发现文档、客户端凭据、授权码 PKCE 与设备码流程。

## 启动

准备 curl、jq 和 OpenSSL，在仓库根目录启动。该示例只适合本机演练，允许 HTTP，每次启动都生成临时 ES256 密钥。`/demo/login` 写入演示用户 Cookie，也可以用 `x-demo-user` 指定演示主体。两种方式都没有核验真实身份。重启后重新申请令牌。

```bash
cargo run --locked -p kxed-example-oauth-provider
```

## 验证

另开终端检查发现文档、JWKS 与受保护资源元数据。发行者为 `http://127.0.0.1:8080`，资源标识为 `http://127.0.0.1:8080/api/mcp`，访问工具列表需要 `mcp:read`。

```bash
curl --fail http://127.0.0.1:8080/.well-known/openid-configuration; echo
curl --fail http://127.0.0.1:8080/.well-known/jwks.json; echo
curl --fail http://127.0.0.1:8080/.well-known/oauth-protected-resource; echo
```

未带令牌访问受保护资源应返回 `401` 与 RFC 9728 `WWW-Authenticate` 头。

```bash
curl -i http://127.0.0.1:8080/api/mcp/tools
```

### 客户端凭据

预置的机密客户端 `demo-web` 使用 HTTP Basic。核对工具列表响应中的 `client_id` 是否为 `demo-web`。

```bash
token="$(curl --fail -s -u demo-web:demo-secret \
  -d 'grant_type=client_credentials&scope=mcp:read' \
  http://127.0.0.1:8080/oauth2/token | jq -er .access_token)"
curl --fail -H "Authorization: Bearer $token" http://127.0.0.1:8080/api/mcp/tools; echo
```

### 授权码和 PKCE

用 `demo-web` 已登记的回调地址请求授权码。这个客户端跳过同意页。下面只在本机演示里指定用户 `alice`，跟随重定向取得回调 JSON，再检查 `state` 和 `code`。

```bash
issuer=http://127.0.0.1:8080
callback="$issuer/demo/callback"
state="$(openssl rand -hex 16)"
verifier="$(openssl rand -hex 32)"
challenge="$(printf %s "$verifier" | openssl dgst -sha256 -binary | openssl base64 -A | tr '+/' '-_' | tr -d '=')"
reply="$(curl --fail --silent --show-error --location --get "$issuer/oauth2/authorize" \
  -H 'x-demo-user: alice' -d response_type=code -d client_id=demo-web \
  --data-urlencode "redirect_uri=$callback" --data-urlencode 'scope=openid mcp:read' \
  -d "state=$state" -d "code_challenge=$challenge" -d code_challenge_method=S256)"
code="$(printf %s "$reply" | jq -er --arg expected "$state" 'select(.state == $expected and .error == null) | .code')"
```

只有状态匹配且拿到授权码，才可用原来的 `verifier` 兑换令牌。授权码只能使用一次。若校验或兑换失败，从生成新 `state` 开始重新授权。

```bash
if [ -n "$code" ]; then
  grant="$(curl --fail --silent --show-error -u demo-web:demo-secret "$issuer/oauth2/token" \
    -d grant_type=authorization_code --data-urlencode "code=$code" \
    --data-urlencode "redirect_uri=$callback" -d "code_verifier=$verifier")"
  printf %s "$grant" | jq '{token_type, expires_in, has_id_token: has("id_token")}'
  access="$(printf %s "$grant" | jq -er .access_token)"
  curl --fail -H "Authorization: Bearer $access" "$issuer/api/mcp/tools"
fi
```

### 设备码

公开客户端 `demo-cli` 不需要客户端密钥。先申请设备码，只显示供用户核对的验证码、验证网址、有效时间和轮询间隔。

```bash
device="$(curl --fail --silent --show-error -d 'client_id=demo-cli&scope=openid%20mcp:read' \
  http://127.0.0.1:8080/oauth2/device_authorization)"
printf %s "$device" | jq '{verification_uri_complete, user_code, expires_in, interval}'
```

在本机浏览器打开 `verification_uri_complete`，核对验证码后批准。等满 `interval` 指定的秒数，再回原终端兑换一次。

```bash
device_code="$(printf %s "$device" | jq -er .device_code)"
curl --silent --show-error -d 'grant_type=urn:ietf:params:oauth:grant-type:device_code' \
  -d client_id=demo-cli --data-urlencode "device_code=$device_code" \
  http://127.0.0.1:8080/oauth2/token | jq '{error, token_type, expires_in, has_access_token: has("access_token")}'
```

`authorization_pending` 表示尚未批准，`slow_down` 表示要延长轮询间隔。用户拒绝、验证码过期或兑换成功时停止轮询。结束演练后退出终端，清除本次会话里的代码和令牌。

### 测试范围

示例的集成测试覆盖发现文档、JWKS、资源保护、客户端凭据和设备码签发。完整授权流程另见 [OIDC 测试](../../crates/plugins/src/auth/provider/tests/oidc.rs)、[设备码测试](../../crates/plugins/src/auth/provider/tests/device.rs)和[授权服务端说明](../../crates/plugins/docs/OAUTH-PROVIDER.md)。


```bash
cargo test --locked -p kxed-example-oauth-provider
```

## 源码

[Cargo.toml](Cargo.toml) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [src/tests.rs](src/tests.rs)
