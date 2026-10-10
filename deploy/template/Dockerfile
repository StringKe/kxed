# syntax=docker/dockerfile:1
FROM rust:1.98.1-bookworm AS builder
ARG KXED_REVISION=unknown
ENV KXED_BUILD_REVISION=${KXED_REVISION}
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/src/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo build --locked --release --bin my-app \
    && install -D target/release/my-app /out/my-app

FROM debian:bookworm-slim
ARG KXED_REVISION=unknown
LABEL org.opencontainers.image.revision="${KXED_REVISION}"
RUN apt-get update \
    && apt-get install --yes --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd --gid 10001 app \
    && useradd --uid 10001 --gid 10001 --no-create-home --shell /usr/sbin/nologin app \
    && install -d -o 10001 -g 10001 -m 0700 /var/lib/kxed
COPY --from=builder /out/my-app /usr/local/bin/my-app
COPY config /etc/kxed
RUN install -d /etc/kxed/environments/production
WORKDIR /var/lib/kxed
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__SERVER__HTTP__BIND=0.0.0.0:8080 \
    KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090
# 不注册 SecurityPlugin 的应用由前置网关承担 CSRF、Origin、安全头与限流，业务端口离开回环要显式承认；注册了的应用删掉这一行。
ENV KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true
# 运维端口 9090 不写进 EXPOSE，docker run -P 不会把无认证的 /metrics 发布出去
EXPOSE 8080/tcp
USER 10001:10001
# 注册了 SecurityPlugin 的应用在预检前加 KXED__SECURITY__TRUSTED_PROXY__POLICY=peer：policy 不进镜像，由部署清单按拓扑写 peer 或 forwarded_headers。
RUN KXED_CONFIG_CHECK=1 /usr/local/bin/my-app
HEALTHCHECK CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
ENTRYPOINT ["/usr/local/bin/my-app"]
