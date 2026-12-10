# Native Shell 插件（`nsh`）

为 [Native Shell（nsh.dev）](https://nsh.dev/zh-CN/) 跨平台 Native 客户端提供全栈服务端支撑：

1. **`.nshpkg` 签名包与 OTA 更新服务**：托管 `.nshpkg` 包与元数据（雪花主键、SHA-256 摘要、`min_runtime`、严格递增 `build` 防回滚），自动提供 `latest.json`、Ed25519 分离签名 `latest.json.sig`、多语言发行说明 `notes.<locale>.md`、同源资产下载与严格递增 `sequence` 的签名吊销列表 `revocations.json`（自动过滤已吊销包与密钥）。
2. **原生 App 整包更新服务（App Updates）**：支持按平台目标（`macos-aarch64`、`windows-x86_64`、`linux-x86_64`、`ios`、`android`）发布归档、商店外链与 zstd 差分补丁。
3. **NSH Web 静态托管与开发代理**：托管 `nsh package --target web` 静态产物（`.wasm` `application/wasm` MIME、哈希资产长缓存、`index.html` `no-cache` 与 SPA 回退、路径穿越拦截），支持开发期一键反向代理 `nsh dev`。
4. **NSH TSX RPC 客户端生成**：通过 `generate_nsh_rpc_client` 从 `./app rpc describe` 产出适配 NSH QuickJS `fetch` 与 `nsh` `signal` 的类型安全客户端（默认 `SnowflakeId = string` 防 JS 53 位精度丢失）。

## 存储契约与可选默认实现

- 核心只依赖 `NshStore` trait，业务可通过 `NshPlugin::new().with_store(...)` 替换任意自定义存储。
- 内置零依赖 `MemoryNshStore`（默认）与可选 SQL 后端 `SqlNshStore`（开启 `nsh-sql` feature，支持 `NshTables::with_prefix(...)` / `NshTables::new(...)` 动态表名，默认 `kxed_nsh_*`，全表雪花主键）。

## 公开 HTTP 端点（默认前缀 `/_nsh`）

- `GET {prefix}/updates/{app_id}/{channel}/latest.json`：合并 App 整包与未吊销 OTA 包的更新清单。
- `GET {prefix}/updates/{app_id}/{channel}/latest.json.sig`：Ed25519 Base64 分离签名。
- `GET {prefix}/updates/{app_id}/{channel}/notes.<locale>.md`：多语言发行说明。
- `GET {prefix}/updates/{app_id}/{channel}/assets/{file_name}`：同源 `.nshpkg` / 归档 / 补丁下载（附 `X-Content-SHA256`）。
- `GET {prefix}/revocations/{app_id}/revocations.json`：最新签名吊销列表。
