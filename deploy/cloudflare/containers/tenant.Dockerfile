# syntax=docker/dockerfile:1.27@sha256:4edf897a3ffa55b89f906fc8cc78afdb3f1834cc9c7083565e611a8a7d5fe99e
# 上下文由 cargo xtask cloudflare build 生成。SQLite 在容器的临时磁盘上，每次冷启动建新库、写种子账户。
FROM --platform=linux/amd64 debian:bookworm-slim@sha256:3783cc01769c7b2b1b83a5c5ad96c815348e28ed7da68e2e3687004faa906251

RUN install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed
COPY bin/kxed-example-fly-tenant /usr/local/bin/kxed-example-fly-tenant
COPY config /etc/kxed

WORKDIR /var/lib/kxed
# 种子密码是官网示例页公开的演示密码；app.key 每次启动随机生成，库也随之重建，旧 session 不需要再认。
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__DATABASE__URL=sqlite:///var/lib/kxed/fly-tenant.sqlite?mode=rwc \
    KXED__FLY_TENANT__SEED_PASSWORD=tenant-demo-2026

EXPOSE 8080/tcp
USER 10001:10001
ENTRYPOINT ["/bin/sh", "-c", "KXED__APP__KEY=\"$(head -c 64 /dev/urandom | base64 -w 0)\" && export KXED__APP__KEY && kxed-example-fly-tenant migrate up && kxed-example-fly-tenant db seed --force && exec kxed-example-fly-tenant"]
