# 员工统一身份示例（Fly + Passkey + OIDC + 受限 MCP）

在单个服务内把四张表组成的统一身份模块同时接入 `FlyAccountPlugin::with_identity`、Passkey、OIDC 授权服务端（`IdentityOidcSubjects`）与受限只读 MCP（`IdentityMcpAuthenticator` + RFC 9728 发现元数据），验证各插件共用同一 `staff` Realm 且互不冲突。

## 启动

在仓库根目录启动。该示例使用内存身份存储与临时 ES256 签名密钥，只适合本机演练。WebAuthn 不接受 IP 地址，在浏览器里试 `/api/auth/passkey/*` 时用 `http://localhost:8080` 打开。

```bash
cargo run --locked -p kxed-example-identity-staff-oidc
```

## 验证

另开终端核对 Fly 登录页、OIDC 发现文档、RFC 9728 受保护资源元数据与受限 MCP 的 `WWW-Authenticate` 响应头。

```bash
curl --fail http://127.0.0.1:8080/account/login > /dev/null
curl --fail http://127.0.0.1:8080/.well-known/openid-configuration; echo
curl --fail http://127.0.0.1:8080/.well-known/oauth-protected-resource; echo
curl -i -X POST http://127.0.0.1:8080/mcp \
  -H 'Accept: application/json, text/event-stream' \
  -H 'Content-Type: application/json' \
  -d '{"jsonrpc":"2.0","id":1,"method":"tools/list"}'
```

### 测试范围

集成测试覆盖员工开户、工号绑定与 Fly 表单登录（`SessionPlugin` / `AuthPlugin` 会话直接走通 OIDC 授权码签发）、Passkey 登记与登录的发起（`IdentityPlugin::with_passkey_verifier` 注册了 `WebauthnPasskeyVerifier`，没有通过签名核对的响应换不到会话）、既有 `kxed_sid_staff` 会话与 OIDC 客户端准入校验（`check_client_access`）、受限 MCP 的 RFC 9728 401 响应头以及员工 PAT 签发、调用与吊销即时失效。更多机制见[统一身份底座](../../crates/plugins/docs/IDENTITY.md)。

```bash
cargo test --locked -p kxed-example-identity-staff-oidc
```

## 源码

[Cargo.toml](Cargo.toml) · [src/lib.rs](src/lib.rs) · [src/main.rs](src/main.rs) · [src/tests.rs](src/tests.rs)
