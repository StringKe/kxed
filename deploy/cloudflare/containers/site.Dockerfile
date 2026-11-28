# syntax=docker/dockerfile:1.27@sha256:4edf897a3ffa55b89f906fc8cc78afdb3f1834cc9c7083565e611a8a7d5fe99e
# 上下文由 cargo xtask cloudflare build 生成：bin/ 是交叉编译好的 amd64 二进制，config/ 带 production overlay，docs/ 是仓库的 Markdown。
FROM --platform=linux/amd64 debian:bookworm-slim@sha256:3783cc01769c7b2b1b83a5c5ad96c815348e28ed7da68e2e3687004faa906251

RUN install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed
COPY bin/kxed-example-site /usr/local/bin/kxed-example-site
COPY config /etc/kxed
COPY docs /usr/share/kxed/docs

WORKDIR /var/lib/kxed
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__SITE__DOCS_ROOT=/usr/share/kxed/docs

EXPOSE 8080/tcp
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/kxed-example-site"]
