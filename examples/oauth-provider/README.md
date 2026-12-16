# OAuth 2.1、OIDC 1.0 与 Device Code 服务端

运行独立的 OAuth 2.1 授权服务器、OIDC 身份提供方与受保护资源端，验证发现文档、客户端凭据、授权码 PKCE 与设备码流程。

## 启动

在仓库根目录启动示例（启动时生成演示用临时 ES256 密钥）：

```bash
cargo run --locked -p kxed-example-oauth-provider
```

## 验证

另开终端依次检查发现文档、JWKS、受保护资源元数据与受保护接口：

```bash
curl --fail http://127.0.0.1:8080/.well-known/openid-configuration; echo
curl --fail http://127.0.0.1:8080/.well-known/jwks.json; echo
curl --fail http://127.0.0.1:8080/.well-known/oauth-protected-resource; echo
```

未带令牌访问受保护资源应返回 `401` 与 RFC 9728 `WWW-Authenticate` 头：

```bash
curl -i http://127.0.0.1:8080/api/mcp/tools
```

使用预置客户端 `demo-web` 获取 `client_credentials` 令牌并访问受保护资源：

```bash
token="$(curl --fail -s -u demo-web:demo-secret \
  -d 'grant_type=client_credentials&scope=mcp:read' \
  http://127.0.0.1:8080/oauth2/token | jq -r .access_token)"
curl --fail -H "Authorization: Bearer $token" http://127.0.0.1:8080/api/mcp/tools; echo
```

发起 RFC 8628 设备码流程并在浏览器打开返回的用户验证地址完成确认：

```bash
curl --fail -s -d 'client_id=demo-cli&scope=openid%20mcp:read' \
  http://127.0.0.1:8080/oauth2/device_authorization; echo
```

运行集成测试：

```bash
cargo test --locked -p kxed-example-oauth-provider
```

## 源码

[Cargo.toml](Cargo.toml) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [src/tests.rs](src/tests.rs)
