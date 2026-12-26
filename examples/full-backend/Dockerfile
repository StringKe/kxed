# syntax=docker/dockerfile:1.27@sha256:4edf897a3ffa55b89f906fc8cc78afdb3f1834cc9c7083565e611a8a7d5fe99e
# Docker Hub 官方 library/rust 尚未发布 1.101.0-bookworm 时，固定最新官方 bookworm 基础镜像并用 rustup 安装与 rust-toolchain.toml 一致的 1.101.0。
FROM rust:1.100.1-bookworm@sha256:ee8a3230f0354f37138a93947f3e75893448215e160623e125340aa2da114b1d AS builder
ARG RUST_TOOLCHAIN=1.101.0
RUN rustup toolchain install "${RUST_TOOLCHAIN}" --profile minimal \
    && rustup default "${RUST_TOOLCHAIN}"

# kxed_build_info 的 revision label 在编译期读取 KXED_BUILD_REVISION，未传时为 unknown。
ARG KXED_REVISION=unknown
ENV KXED_BUILD_REVISION=${KXED_REVISION}
WORKDIR /src
COPY . .
# target 与 Cargo 下载缓存留在 BuildKit cache mount 里，不进镜像层，产物在同一步复制到 /out。
RUN --mount=type=cache,target=/src/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo build --locked --release -p kxed-example-full-backend \
    && install -D -m 0755 target/release/kxed-example-full-backend /out/kxed-example-full-backend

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

COPY --from=builder /out/kxed-example-full-backend /usr/local/bin/kxed-example-full-backend
COPY --chmod=0755 examples/full-backend/entrypoint.sh /usr/local/bin/kxed-entrypoint
COPY examples/full-backend/config /etc/kxed

WORKDIR /var/lib/kxed

# .dockerignore 排除了带演示密钥的 local overlay，未注入 auth.jwt.secret 或 app.key（session cookie 密钥由它派生）时拒绝启动。
# glibc 各 arena 保留已释放块会让 RSS 远超框架预算，原因与取值见 deploy/README.md「内存分配器」。
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__SERVER__PUBLIC__ENABLED=true \
    KXED__SERVER__HTTP__BIND=0.0.0.0:8080 \
    KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090 \
    KXED__SERVER__TCP__LISTENERS__MAIN__BIND=0.0.0.0:9443 \
    KXED__SERVER__UDP__LISTENERS__MAIN__BIND=0.0.0.0:9444 \
    KXED__TASKS__EXECUTION__ENABLED=true \
    KXED__TASKS__SCHEDULING__ENABLED=true

# 非回环 HTTP 绑定必须带 management 端口，/healthz、/readyz 与 /metrics 只在 9090 上应答；
# 9090 不写进 EXPOSE，docker run -P 不会把无认证的 /metrics 发布出去，部署清单按需显式映射。
EXPOSE 8080/tcp 9443/tcp 9444/udp
USER 10001:10001
HEALTHCHECK --interval=10s --timeout=2s --start-period=5s --retries=3 \
    CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
# 必填密钥由部署注入，构建期预检不成立；入口脚本在启动服务前带着命令行的全局选项预检，运维命令直接 exec，见 entrypoint.sh。
ENTRYPOINT ["/usr/local/bin/kxed-entrypoint"]
