# RPC 协议和客户端

服务端先判断调用者使用什么协议。已经使用 kxed 客户端的应用，可直接通过 `/_rpc` 访问公开的 Procedure。对接 gRPC、JSON-RPC 或 MCP 时，再注册对应适配器。客户端代码从同一份过程描述生成，见[离线生成命令](#离线客户端代码生成与-vite-集成)。

## 服务端协议适配

| 子模块 | Cargo feature | 入口插件 | 文档 |
| --- | --- | --- | --- |
| `rpc::grpc` | `rpc-grpc` 和 `http2` | `GrpcProceduresPlugin` 将对外过程映射为单次响应或服务端流 | [gRPC](RPC-GRPC.md) |
| `rpc::jsonrpc` | `rpc-jsonrpc` | `JsonRpcPlugin` 使用应用路由，`JsonRpcRouter` 可独立监听。出站 `JsonRpcClient` 另需 `http-client` | [JSON-RPC](RPC-JSONRPC.md) |
| `rpc::mcp` | `rpc-mcp`，当前源码示例另开 `outbox` 补齐依赖 | `McpPlugin` 提供默认工具列表、治理模式或受限只读查询 | [MCP](RPC-MCP.md) |

默认对外过程和允许匿名调用的过程是两个概念。需要登录的接口要配置[身份认证](AUTH.md)并测试无凭据时的反应。MCP 的受限模式另有显式登记内部只读查询的入口。

## 离线客户端代码生成与 Vite 集成

在主包开启对应特性即可运行离线命令，无需注册服务端协议插件。Java、PHP 和 TypeScript 的 HTTP 客户端使用 `/_rpc/<过程名>`，不依赖上表的协议路由。

1. 使用和服务端一致的特性构建应用，执行 `./app rpc describe > server.json`。运行时加载的限流、登录态等信息不在静态描述内。
2. 从这份 `server.json` 分别生成需要的客户端。Vite 插件通过独立命令写出，后续可以在开发服务器内同步契约。
3. 在 CI 中重新导出描述，再对固定的输出文件执行同样的生成命令并加 `--check`。不一致时先审阅契约变化，再重新生成。若继续传入旧的描述文件，检查无法发现服务端刚增加的字段。

| 子模块 | Cargo feature | CLI 命令 | 文档 |
| --- | --- | --- | --- |
| `rpc::codegen::ts` | `rpc-ts` | `./app rpc ts` | [TypeScript](RPC-TS.md) |
| `rpc::codegen::java` | `rpc-java` | `./app rpc java` | [Java](RPC-JAVA.md) |
| `rpc::codegen::php` | `rpc-php` | `./app rpc php` | [PHP](RPC-PHP.md) |
| `rpc::codegen::vite` | `vite` | `./app vite plugin` | [Vite](VITE.md) |
