FROM rust:1.99.0-bookworm@sha256:59037199c44290f2befcdd58dcc540164763fc296950255aaefeef096a1866b0 AS builder

# kxed_build_info 的 revision label 在编译期读取 KXED_BUILD_REVISION，未传时为 unknown。
ARG KXED_REVISION=unknown
ENV KXED_BUILD_REVISION=${KXED_REVISION}
WORKDIR /src
COPY . .
RUN cargo build --locked --release -p kxed-example-full-backend

FROM debian:bookworm-slim@sha256:3783cc01769c7b2b1b83a5c5ad96c815348e28ed7da68e2e3687004faa906251

ARG KXED_REVISION=unknown
ARG KXED_VERSION=unknown
LABEL org.opencontainers.image.title="kxed-full-backend" \
      org.opencontainers.image.source="https://github.com/StringKe/kxed" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${KXED_VERSION}" \
      org.opencontainers.image.revision="${KXED_REVISION}"

# Debian 安全软件包的 revision 跟随所选 base image repository。
# hadolint ignore=DL3008,DL3009
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl \
    && groupadd --gid 10001 kxed \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin kxed \
    && install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed \
    && find /var/lib/apt/lists -mindepth 1 -delete

COPY --from=builder /src/target/release/kxed-full-backend /usr/local/bin/kxed-full-backend
COPY examples/full-backend/config /etc/kxed

WORKDIR /var/lib/kxed

# production 不加载 local overlay 里的演示密钥，未注入 access.jwt_key_base64 或 session.cookie.protection.key_base64 时拒绝启动。
# glibc 各 arena 保留已释放块会让 RSS 远超框架预算，原因与取值见 deploy/README.md「内存分配器」。
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__SERVER__PUBLIC__ENABLED=true \
    KXED__SERVER__HTTP__BIND=0.0.0.0:8080 \
    KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090 \
    KXED__SERVER__TCP__BIND=0.0.0.0:9443 \
    KXED__SERVER__UDP__BIND=0.0.0.0:9444 \
    KXED__TASKS__EXECUTION__ENABLED=true \
    KXED__TASKS__SCHEDULING__ENABLED=true

# 非回环 HTTP 绑定必须带 management 端口，/healthz、/readyz 与 /metrics 只在 9090 上应答。
EXPOSE 8080/tcp 9090/tcp 9443/tcp 9444/udp
USER 10001:10001
HEALTHCHECK --interval=10s --timeout=2s --start-period=5s --retries=3 \
    CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
ENTRYPOINT ["/usr/local/bin/kxed-full-backend"]
