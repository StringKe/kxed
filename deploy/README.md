# deploy

四种部署形态，全部运行 `examples/full-backend` 生成的同一个 image 或同一个二进制。

业务代码、API、facade 和 artifact 不随部署形态改变。拓扑只由配置决定：`N=1` 是普通 backend 进程，`N>1` 只增加执行面。任何目录下都不存在只在某种部署下才能用的应用写法。

- [`compose/`](compose/) -- Docker Compose，五种拓扑：`n1`、`nginx`、`caddy`、`split`、`full-stack`
- [`ec2/`](ec2/) -- systemd 单元与七份环境预设，假定 Debian 或 Ubuntu、systemd、私有 VPC DNS
- [`k8s/`](k8s/) -- Kustomize base 与 overlay，含 `app`、`split`、Ingress、Gateway API 与两阶段回滚
- [`observability/`](observability/) -- Prometheus rule file，二十二条告警，用固定 digest 的 promtool 验证

`split` 拓扑用配置开关把公网连接与后台执行分到不同进程组，不引入第二套 API，也不公开执行类型选择器。

## 验证

```bash
deploy/compose/validate.sh
tests/deploy/static.sh
```

改动本目录任何资产都要跑这两条，另见 `verification-gates` rule 的额外触发条款。

安全约束：运维端口只走私网；`fabric.psk` 只经 Secret 或配置目录引用，deploy 下任何资产都不得出现带取值的 `KXED__FABRIC__PSK`。
