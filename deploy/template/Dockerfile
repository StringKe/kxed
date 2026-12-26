# syntax=docker/dockerfile:1
FROM rust:1.101.0-bookworm AS builder
ARG KXED_REVISION=unknown
ENV KXED_BUILD_REVISION=${KXED_REVISION}
WORKDIR /src
COPY . .
RUN --mount=type=cache,target=/src/target,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,target=/usr/local/cargo/git,sharing=locked \
    cargo build --locked --release --bin my-app \
    && install -D target/release/my-app /out/my-app

# 可选 Node 构建阶段（同源托管 Vite SPA 产物，应用需启用 static-files 特性，详见 deploy/README.md）：
# FROM node:22-bookworm-slim AS web
# WORKDIR /app/web

# COPY web/package*.json ./
# RUN npm ci
# COPY web ./

# RUN npm run build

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
# 可选：与上方 web 阶段配合，将 Vite 构建产物打入镜像并启用 static_files.spa 同源托管：
# COPY --from=web /app/web/dist /srv/web
COPY config /etc/kxed
RUN install -d /etc/kxed/environments/production
WORKDIR /var/lib/kxed
ENV MALLOC_ARENA_MAX=2 \
    KXED_ENV=production \
    KXED_CONFIG_DIR=/etc/kxed \
    KXED__SERVER__HTTP__BIND=0.0.0.0:8080 \
    KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090
# ENV KXED__STATIC_FILES__SPA__DIR=/srv/web
# 运维端口 9090 不写进 EXPOSE，docker run -P 不会把无认证的 /metrics 发布出去
EXPOSE 8080/tcp
# 业务端口离开回环而没有 SecurityPlugin 时启动失败；CSRF 与 Origin 由 SecurityPlugin 或应用自己（SessionPlugin 同步器令牌）承担，参考网关不做这两项。只有不带 cookie 会话、已有其他 CSRF 措施的应用才放行：在部署清单里写下一行这一项，或取消它的注释写进镜像。
# ENV KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true
USER 10001:10001
# 预检只在这一条 RUN 上临时放行，不进镜像。注册了 SecurityPlugin 的应用把前缀换成 KXED__SECURITY__TRUSTED_PROXY__POLICY=peer：policy 由部署清单按拓扑写 peer 或 forwarded_headers。
RUN KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true /usr/local/bin/my-app config check
HEALTHCHECK CMD ["curl", "--fail", "--silent", "http://127.0.0.1:9090/healthz"]
ENTRYPOINT ["/usr/local/bin/my-app"]
