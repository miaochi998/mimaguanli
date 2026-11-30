# 09 · CI/CD 与发布部署流程

> 状态：已定稿（2026-11-30）
> 决策变更：**不设独立测试服务器**，开发环境验证通过后直接部署生产环境（192.168.2.10）。本文因此补上「无预发环境」的风险控制。

---

## 1. 完整工作流

```
本地开发（macOS）
   │  文档先行 → 编码 → 本地测试（cargo test / pnpm test / Playwright）
   ▼
git push → GitHub（miaochi998/mimaguanli，私有）
   │
   ├── push 到任意分支：ci.yml 跑测试（不发布）
   │
   ▼
打 tag v0.1.0 → release.yml
   ├── 构建 Web 静态产物 → 打进服务端镜像
   ├── 构建 linux/amd64 镜像 → DockerHub (miaochi/mimaguanli:v0.1.0 + latest)
   ├── 构建 macOS .dmg → GitHub Release
   ├── 构建 Windows .msi → GitHub Release
   └── 构建 Android .apk → GitHub Release
   │
   ▼
Portainer（.10 生产）堆栈：拉新镜像 → 重建容器 → 验证
   │
   ├── 验证通过：对外可用
   └── 验证失败：改回上一个 tag 回滚
```

---

## 2. GitHub Actions 设计

### 2.1 `.github/workflows/ci.yml`（每次 push）

```yaml
on: [push, pull_request]
jobs:
  rust:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: cargo fmt --check
      - run: cargo clippy --workspace -- -D warnings
      - run: cargo test --workspace          # ★ 含加密测试向量
        env: { RUST_BACKTRACE: 1 }
  web:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - uses: pnpm/action-setup@v4
      - run: pnpm install --frozen-lockfile
      - run: pnpm run lint
      - run: pnpm run build
      - run: pnpm run test:wasm              # ★ WASM 侧跑同一份 vectors.json
  forbid-innerhtml:                          # ★ 规则 W3 的自动化门禁
    runs-on: ubuntu-latest
    steps:
      - uses: actions/checkout@v4
      - run: |
          if grep -rn "innerHTML\|dangerouslySetInnerHTML" apps/web/src crates/ ; then
            echo "禁止使用 innerHTML 渲染卡片内容（规则 W3）"; exit 1
          fi
```

### 2.2 `.github/workflows/release.yml`（打 tag 时）

```yaml
on:
  push:
    tags: ['v*']
jobs:
  web:
    runs-on: ubuntu-latest
    steps: [... pnpm build, upload artifact: web-dist ...]

  server:
    needs: web
    runs-on: ubuntu-latest
    steps:
      - uses: docker/setup-buildx-action@v3
      - uses: docker/login-action@v3
        with:
          username: ${{ secrets.DOCKERHUB_USERNAME }}
          password: ${{ secrets.DOCKERHUB_TOKEN }}
      - uses: docker/build-push-action@v6
        with:
          platforms: linux/amd64
          push: true
          tags: |
            ${{ secrets.DOCKERHUB_USERNAME }}/mimaguanli:${{ github.ref_name }}
            ${{ secrets.DOCKERHUB_USERNAME }}/mimaguanli:latest
          # Dockerfile 内 COPY web-dist 进去（同源托管）

  desktop-macos:
    runs-on: macos-14
    steps: [... cargo tauri build --target universal-apple-darwin ...]

  desktop-windows:
    runs-on: windows-latest
    steps: [... cargo tauri build ...]

  android:
    runs-on: ubuntu-latest
    steps:
      - uses: actions/setup-java@v4
      - run: cargo ndk ...   # uniffi 生成 Kotlin 绑定
      - run: ./gradlew assembleRelease

  release:
    needs: [server, desktop-macos, desktop-windows, android]
    steps: [ softprops/action-gh-release 上传全部产物 + CHANGELOG ]
```

**注意：** `DOCKERHUB_USERNAME` / `DOCKERHUB_TOKEN` 已配为仓库 Secrets，Actions 自动读取，**token 不出现在任何日志里**。

---

## 3. 版本号策略

- Git tag 是唯一真源：`v0.1.0` → 版本 `0.1.0`
- 构建时用脚本注入到 `Cargo.toml` / `tauri.conf.json` / `package.json` / 前端 `VERSION` 常量
- 二进制 `--version` 与 `/healthz` 返回的 `version` 必须一致
- 镜像 tag：`v0.1.0` + `latest`；**生产固定用具体版本号，不用 latest**（回滚靠它）

---

## 4. Dockerfile（含 Web 静态托管）

```dockerfile
# 阶段一：构建 Web
FROM node:22-alpine AS web
WORKDIR /web
COPY package.json pnpm-lock.yaml ./
RUN corepack enable && pnpm install --frozen-lockfile
COPY . .
RUN pnpm --filter web build            # → /web/apps/web/dist

# 阶段二：构建服务端
FROM rust:1.83-slim AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
RUN cargo build --release -p pm-server

# 阶段三：运行时
FROM debian:bookworm-slim
RUN useradd -r -u 10001 pm && apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /src/target/release/pm-server /usr/local/bin/pm-server
COPY --from=web /web/apps/web/dist /srv/web          # ★ Web 与 API 同源
USER pm
EXPOSE 8080
ENV PM_DATA_DIR=/data PM_LISTEN_ADDR=0.0.0.0:8080 PM_WEB_DIR=/srv/web
VOLUME ["/data"]
HEALTHCHECK --interval=30s --timeout=3s --start-period=10s \
  CMD ["/usr/local/bin/pm-server","healthcheck"]
ENTRYPOINT ["/usr/local/bin/pm-server"]
```

**同源托管规则：**
- `/` → 静态文件（SPA fallback 到 `index.html`）
- `/api/v1/*` → REST API
- `/healthz` → 健康检查
- 服务端负责下发 CSP / `X-Content-Type-Options` 等安全头（见 08 §3.1 W1/W6）

### 4.2 Caddy 需要两个站点（同一容器）

```caddyfile
{
    admin 0.0.0.0:2019
}

app.bonnei.com {
    tls /certs/fullchain.pem /certs/privkey.pem
    reverse_proxy pm-app:8080
}

mima.bonnei.com {
    tls /certs/fullchain.pem /certs/privkey.pem
    reverse_proxy pm-app:8080          # 同一个容器，Web 端同源
}
```

证书文件必须同时覆盖两个域名（重新签发，见 08 §8.3）。

> 如果暂时不想动证书，也可以**先只用 `app.bonnei.com`**（浏览器打开 `https://app.bonnei.com/` 即是 Web 端，完全同源）。`mima.bonnei.com` 作为后续优化，不阻塞第一版。**我在实现上两种都支持，纯配置差异。**

---

## 5. Portainer 部署（生产环境 .10）

### 5.1 堆栈定义（独立堆栈，连接外部网络）

```yaml
services:
  pm-app:
    image: miaochi/mimaguanli:v0.1.0      # ★ 固定版本，不用 latest
    container_name: pm-app
    restart: unless-stopped
    networks: [pm_pm-net]
    volumes:
      - /srv/pm/data:/data
    environment:
      TZ: Asia/Shanghai
      PM_DATA_DIR: /data
      PM_LOG_FORMAT: json
      PM_LOG_LEVEL: info
    mem_limit: 512m
    healthcheck:
      test: ["CMD", "/usr/local/bin/pm-server", "healthcheck"]
      interval: 30s
      timeout: 3s
      retries: 3
      start_period: 10s

networks:
  pm_pm-net:
    external: true
```

> **为什么是独立堆栈而不是塞进现有的 `pm` 堆栈**：独立堆栈更新应用时不会重启 Caddy/acme/CoreDNS，减少无关中断。通过 `external: true` 接入已有网络即可。

### 5.2 首次部署步骤

1. Portainer → Stacks → Add stack → 粘贴上面 yaml
2. 命名 `pm`
3. 部署 → 检查容器 `pm-app` 健康
4. `.10` 上 `curl -s localhost:8080/healthz`（需 `-p 127.0.0.1:8080:8080`）
5. 浏览器访问 `https://app.bonnei.com/`（连上 WireGuard 后）

### 5.3 更新版本

```
Portainer → Stacks → pm → Editor → 改 image tag → Update the stack
```

或勾选 **Re-pull image and redeploy**。

**不要用 Portainer 的 webhook 自动更新**：密码类应用宁可多一步人工确认，也不要半夜被自动更新。

---

## 6. 没有预发环境的风险控制（重要）

原计划有测试服务器，现改为「本地验证后直接上生产」。这放大了每次更新的风险，因此必须建立硬性纪律：

### 6.1 每次上生产前的必做清单

| # | 步骤 | 谁做 |
|---|---|---|
| 1 | 本地 `docker build` 出与生产同架构（linux/amd64）的镜像，用 `docker run` 完整跑一遍 | 我 |
| 2 | 本地用 Playwright 跑完 Web 端全部关键路径 | 我 |
| 3 | 校验 `pm-app` 对空库、对已有数据两种情况的启动行为 | 我 |
| 4 | **先备份**：确认 `/srv/pm/data/backup/` 里有当天快照 | 交接确认 |
| 5 | 记录当前运行版本号，作为回滚目标 | 运维 |
| 6 | 更新时间选在**无人使用时段**（建议 22:00 后） | 运维 |
| 7 | 部署后立刻验证：`/healthz` + 登录 + 搜索 + 建一张卡 | 运维或我 |
| 8 | 验证失败 → 改回上一个 tag 重新部署（回滚 < 2 分钟） | 运维 |

### 6.2 首版为何可以放宽

第一个版本是**空库**，没有用户数据，部署失败最坏结果是「用不了」，不是「数据没了」。所以首版可以直接上生产。

**但从第二个版本开始，第 1~8 步一步都不能省。** 这条写进 AGENTS.md。

### 6.3 数据备份是唯一的安全网

代码出错可以回滚，数据坏了只能靠备份。因此：

- 应用每日自动 `VACUUM INTO` 到 `/srv/pm/data/backup/`
- NAS 每日拉取
- **每次版本更新前，额外手动触发一次备份**（更新前数据必须有一份自洽快照）

---

## 7. 版本兼容策略（客户端与服务端不同步的现实）

现实情况：服务端在 Portainer 更新很快，客户端的旧版本可能还在用。所以：

| 规则 | 说明 |
|---|---|
| API 版本前缀 | `/api/v1`，只在破坏性变更时升到 `/api/v2` |
| 向后兼容 | 服务端必须兼容**至少上一个 minor 版本**的客户端 |
| 客户端版本上报 | 请求头带 `X-Client-Version`，服务端日志记录，便于定位问题 |
| 最低版本门槛 | 服务端可配置 `MIN_CLIENT_VERSION`，低于该值返回 `426 Upgrade Required` 并在客户端提示升级 |
| 数据格式 | 密文库内加 `schema_version`，迁移脚本必须可回滚 |

---

## 8. 需要用户/运维确认的剩余项

| # | 事项 | 状态 |
|---|---|---|
| 1 | GitHub 仓库 `miaochi998/mimaguanli` | ✅ 已创建（私有） |
| 2 | `DOCKERHUB_USERNAME` Secret | ✅ 已设（miaochi） |
| 3 | `DOCKERHUB_TOKEN` Secret | ⏳ 待用户执行 `gh secret set DOCKERHUB_TOKEN` |
| 4 | DockerHub 仓库 `miaochi/mimaguanli` | 首次 push 时自动创建，无需手动 |
| 5 | macOS 签名方式（ad-hoc / 开发者账号） | ⏳ 待确认 |
| 6 | 安卓 keystore 生成与保管 | 发版前生成，用户离线保存 |
| 7 | Caddy 是否已配 `reverse_proxy pm-app:8080` | ⏳ 待运维确认 |
