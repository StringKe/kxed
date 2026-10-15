# syntax=docker/dockerfile:1.27@sha256:4edf897a3ffa55b89f906fc8cc78afdb3f1834cc9c7083565e611a8a7d5fe99e
FROM rust:1.98.1-bookworm@sha256:93ce27a88655056a51dbdd8f5f2d7ddc071c7b0070fb288a37b5a285fc83971e AS builder

ARG KXED_REVISION=unknown
ENV KXED_BUILD_REVISION=${KXED_REVISION}
WORKDIR /src
COPY . .
# target 与 Cargo 下载缓存留在 BuildKit cache mount 里，与 full-backend 共用，产物在同一步复制到 /out。
RUN --mount=type=cache,target=/src/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo build --locked --release -p kxed-example-fly-tenant \
    && install -D -m 0755 target/release/kxed-example-fly-tenant /out/kxed-example-fly-tenant

FROM debian:bookworm-slim@sha256:3783cc01769c7b2b1b83a5c5ad96c815348e28ed7da68e2e3687004faa906251

ARG KXED_REVISION=unknown
ARG KXED_VERSION=unknown
LABEL org.opencontainers.image.title="kxed-fly-tenant" \
      org.opencontainers.image.source="https://github.com/StringKe/kxed" \
      org.opencontainers.image.licenses="MIT" \
      org.opencontainers.image.version="${KXED_VERSION}" \
      org.opencontainers.image.revision="${KXED_REVISION}"

# hadolint ignore=DL3008,DL3009
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl \
    && groupadd --gid 10001 kxed \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin kxed \
    && install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed \
    && find /var/lib/apt/lists -mindepth 1 -delete

COPY --from=builder /out/kxed-example-fly-tenant /usr/local/bin/kxed-example-fly-tenant
COPY examples/fly-tenant/config /etc/kxed

WORKDIR /var/lib/kxed

# 业务库地址、TOTP 加密密钥、种子账户密码与 trusted_proxy 由部署注入；local overlay 不在镜像里生效。
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__SERVER__PUBLIC__ENABLED=true \
    KXED__SERVER__HTTP__BIND=0.0.0.0:8080 \
    KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090

EXPOSE 8080/tcp
USER 10001:10001
HEALTHCHECK --interval=10s --timeout=2s --start-period=5s --retries=3 \
    CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
ENTRYPOINT ["/usr/local/bin/kxed-example-fly-tenant"]
