# RPC 协议和客户端

需要让其他服务调用 Procedure 时，选择协议插件。需要给前端或移动端提供类型定义时，选择[客户端生成命令](#离线客户端代码生成与-vite-集成)。

## 服务端协议适配

| 子模块 | Cargo feature | 入口插件 | 文档 |
| --- | --- | --- | --- |
| `rpc::grpc` | `rpc-grpc` | `GrpcProceduresPlugin` | [gRPC](RPC-GRPC.md) |
| `rpc::jsonrpc` | `rpc-jsonrpc` | `JsonRpcPlugin`、`JsonRpcClient` | [JSON-RPC](RPC-JSONRPC.md) |
| `rpc::mcp` | `rpc-mcp` | `McpPlugin` | [MCP](RPC-MCP.md) |

## 离线客户端代码生成与 Vite 集成

在主包开启相应 feature 后即可运行离线命令，无需注册插件。

| 子模块 | Cargo feature | CLI 命令 | 文档 |
| --- | --- | --- | --- |
| `rpc::codegen::ts` | `rpc-ts` | `./app rpc ts` | [TypeScript](RPC-TS.md) |
| `rpc::codegen::java` | `rpc-java` | `./app rpc java` | [Java](RPC-JAVA.md) |
| `rpc::codegen::php` | `rpc-php` | `./app rpc php` | [PHP](RPC-PHP.md) |
| `rpc::codegen::vite` | `vite` | `./app vite plugin` | [Vite](VITE.md) |
