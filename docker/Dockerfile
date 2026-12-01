# syntax=docker/dockerfile:1

# ---------------------------------------------------------------------------
# 阶段一：把 pm-wasm 编译成 WASM
# ---------------------------------------------------------------------------
FROM rust:1.99-slim AS wasm-builder

RUN apt-get update && apt-get install -y --no-install-recommends \
        curl ca-certificates pkg-config \
    && rm -rf /var/lib/apt/lists/* \
    && curl -sSf https://rustwasm.github.io/wasm-pack/installer/init.sh | sh

WORKDIR /src
COPY . .

RUN rustup target add wasm32-unknown-unknown \
    && wasm-pack build crates/pm-wasm --target web --out-dir /wasm-out --release

# ---------------------------------------------------------------------------
# 阶段二：构建 Web 前端（静态文件将由服务端同源托管）
# ---------------------------------------------------------------------------
FROM node:22-alpine AS web-builder

RUN corepack enable
WORKDIR /app

# 先装依赖，利用层缓存
COPY apps/web/package.json apps/web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile --config.minimum-release-age=0

COPY apps/web/ ./
# WASM 产物由上一阶段生成（不放进 git）
COPY --from=wasm-builder /wasm-out ./src/wasm

RUN pnpm exec vite build

# ---------------------------------------------------------------------------
# 阶段三：构建服务端
# ---------------------------------------------------------------------------
FROM rust:1.99-slim AS server-builder

WORKDIR /src
COPY . .
RUN cargo build --release -p pm-server

# ---------------------------------------------------------------------------
# 阶段四：运行时
# ---------------------------------------------------------------------------
FROM debian:bookworm-slim

RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && useradd -r -u 10001 pm

COPY --from=server-builder /src/target/release/pm-server /usr/local/bin/pm-server
# Web 与 API 同源：/ 是静态文件，/api/v1 是接口
COPY --from=web-builder /app/dist /srv/web

USER pm
EXPOSE 8080

ENV PM_DATA_DIR=/data \
    PM_LISTEN_ADDR=0.0.0.0:8080 \
    PM_WEB_DIR=/srv/web \
    PM_LOG_FORMAT=json \
    PM_ALLOWED_HOSTS=app.bonnei.com,mima.bonnei.com \
    TZ=Asia/Shanghai

VOLUME ["/data"]

HEALTHCHECK --interval=30s --timeout=3s --start-period=10s \
    CMD ["/usr/local/bin/pm-server", "healthcheck"]

ENTRYPOINT ["/usr/local/bin/pm-server"]
