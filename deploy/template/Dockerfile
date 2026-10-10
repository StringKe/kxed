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
# 运维端口 9090 不写进 EXPOSE，docker run -P 不会把无认证的 /metrics 发布出去
EXPOSE 8080/tcp
USER 10001:10001
# trusted_proxy.policy 不进镜像：部署清单按拓扑写 peer 或 forwarded_headers，漏写时启动失败，预检只临时带直连取值。
# 没有注册 SecurityPlugin 的应用（含编入了 security feature 但不注册的）删掉这个前缀，并在上面的 ENV 里加 KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true
RUN KXED__SECURITY__TRUSTED_PROXY__POLICY=peer KXED_CONFIG_CHECK=1 /usr/local/bin/my-app
HEALTHCHECK CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
ENTRYPOINT ["/usr/local/bin/my-app"]
