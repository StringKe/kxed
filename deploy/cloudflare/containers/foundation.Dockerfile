# syntax=docker/dockerfile:1.27@sha256:4edf897a3ffa55b89f906fc8cc78afdb3f1834cc9c7083565e611a8a7d5fe99e
# 上下文由 cargo xtask cloudflare build 生成。应用数据全在进程内存里，容器休眠后回到种子数据。
FROM --platform=linux/amd64 debian:bookworm-slim@sha256:3783cc01769c7b2b1b83a5c5ad96c815348e28ed7da68e2e3687004faa906251

RUN install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed
COPY bin/kxed-example-livecell-foundation /usr/local/bin/kxed-example-livecell-foundation
COPY config /etc/kxed

WORKDIR /var/lib/kxed
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed

EXPOSE 8080/tcp
USER 10001:10001
ENTRYPOINT ["/usr/local/bin/kxed-example-livecell-foundation"]
