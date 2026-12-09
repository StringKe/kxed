# RPC 协议适配与客户端代码生成（`rpc`）

`kxed::plugins::rpc` 汇聚基于 `procedure` 元数据的全部服务端协议适配器与离线客户端代码生成器，按细粒度 Cargo feature 按需启用，未启用的子模块不参与编译也不拉取其依赖。

## 服务端协议适配

| 子模块 | Cargo feature | 入口插件 | 文档 |
| --- | --- | --- | --- |
| `rpc::grpc` | `rpc-grpc` | `GrpcProceduresPlugin` | [RPC-GRPC.md](RPC-GRPC.md) |
| `rpc::jsonrpc` | `rpc-jsonrpc` | `JsonRpcPlugin`、`JsonRpcClient` | [RPC-JSONRPC.md](RPC-JSONRPC.md) |
| `rpc::mcp` | `rpc-mcp` | `McpPlugin` | [RPC-MCP.md](RPC-MCP.md) |

## 离线客户端代码生成与 Vite 集成

以下子模块不实现 `Plugin`，仅在开启对应 feature 时向应用二进制登记离线 CLI 命令：

| 子模块 | Cargo feature | CLI 命令 | 文档 |
| --- | --- | --- | --- |
| `rpc::codegen::ts` | `rpc-ts` | `./app rpc ts` | [RPC-TS.md](RPC-TS.md) |
| `rpc::codegen::java` | `rpc-java` | `./app rpc java` | [RPC-JAVA.md](RPC-JAVA.md) |
| `rpc::codegen::php` | `rpc-php` | `./app rpc php` | [RPC-PHP.md](RPC-PHP.md) |
| `rpc::codegen::vite` | `vite` | `./app vite plugin` | [VITE.md](VITE.md) |
