# syntax=docker/dockerfile:1.27@sha256:4edf897a3ffa55b89f906fc8cc78afdb3f1834cc9c7083565e611a8a7d5fe99e
# 上下文由 cargo xtask cloudflare build 生成。服务进程每次启动都迁移并重写演示数据，SQLite 在容器的临时磁盘上。
FROM --platform=linux/amd64 debian:bookworm-slim@sha256:3783cc01769c7b2b1b83a5c5ad96c815348e28ed7da68e2e3687004faa906251

RUN install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed
COPY bin/kxed-example-full-admin /usr/local/bin/kxed-example-full-admin
COPY config /etc/kxed

WORKDIR /var/lib/kxed
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__DATABASE__URL=sqlite:///var/lib/kxed/full-admin.sqlite?mode=rwc

EXPOSE 8080/tcp
USER 10001:10001
# app.key 每次启动随机生成：库在冷启动时重建，旧 session 不需要再认。
ENTRYPOINT ["/bin/sh", "-c", "KXED__APP__KEY=\"$(head -c 64 /dev/urandom | base64 -w 0)\" && export KXED__APP__KEY && exec kxed-example-full-admin"]
