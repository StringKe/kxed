# tests

跨 crate 的仓库级验证。单个 crate 自己的单元测试与集成测试留在各自的 `tests/` 目录，不放这里。

- [`runtime/`](runtime/) -- 进程级运行时验证。起真实的 `examples/full-backend` 与 `examples/hello` 进程，子进程用空环境，验证的是框架零配置默认值
- [`deploy/`](deploy/) -- 部署验证。`static.sh` 不创建云资源，只做渲染与 parsed-object 合同检查；`container-smoke.sh`、`ec2-proxy-smoke.sh` 与两个 k8s runtime 脚本需要真实 Docker 或集群
- [`repo/`](repo/) -- 仓库形状门禁的 fixture，配合 `cargo xtask code-shape`

YAML 解析、Kustomize 合同与全协议 client 由 Rust `xtask` 提供。Shell 只编排 kubectl、Docker、proxy 这类外部进程，不调用仓库内的 Python 或 Ruby 驱动。

外部工具不可用时对应检查报 `SKIP` 而不是静默通过。NGINX 校验只在 `KXED_DEPLOY_DOCKER=1` 的容器路径执行。
