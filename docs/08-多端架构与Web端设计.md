# 08 · 多端架构与 Web 端设计

> 状态：已定稿（2026-11-30，因新增 Web 端与安卓端而补充）
> 背景：原 01 文档曾写「不做网页版」。用户明确要求 Web 端，本文重新定义三端分工与共享架构。

---

## 1. 三端定位矩阵（先定边界，再谈实现）

| 能力 | 桌面（macOS/Win） | Web | 安卓 |
|---|---|---|---|
| 登录 / 解锁 | ✅ | ✅（每次刷新重解锁） | ✅ |
| 搜索 | ✅ | ✅ | ✅ |
| 看卡片详情 | ✅ | ✅ | ✅ |
| 复制密码 | ✅ | ✅ | ✅ |
| **粘贴建卡** | ✅ | ✅ | ✅ |
| 编辑已有卡片 | ✅ | ✅ | ❌ |
| 删除卡片 | ✅ | ✅ | ❌ |
| 空间创建/改名 | ✅ | ❌ | ❌ |
| 成员管理 | ✅ | ❌ | ❌ |
| **密钥轮换** | ✅ | ❌ | ❌ |
| TOTP 设置 | ✅ | ❌ | ❌ |
| 修改主密码 | ✅ | ❌ | ❌ |
| 审计查询 | ✅ | ❌ | ❌ |
| 全局快捷键 | ✅ | — | — |
| 离线可用 | ✅ | ❌ | ✅（只读） |

**分工原则一句话：桌面端是唯一的高危操作入口，Web 和安卓只承担「查」和「记」。**

理由：高危操作（轮换、成员变更、改主密码）频率极低（一年几次），没必要为了它们把最大泄密面（浏览器）暴露在高风险路径上。而「查密码」频率最高，恰好也是风险最低的操作。

---

## 2. 共享架构：一份加密实现，三种绑定

```
                    ┌──────────────────────────────┐
                    │        pm-crypto             │
                    │  Argon2id / HKDF / X25519    │
                    │  XChaCha20-Poly1305 / 封装格式 │
                    │  ★ 测试向量，两端一致 ★        │
                    └──────────┬───────────────────┘
                               │
              ┌────────────────┼────────────────┐
              │                │                │
        ┌─────▼─────┐   ┌──────▼──────┐  ┌──────▼──────┐
        │  原生 Rust  │   │  WASM 绑定   │  │ uniffi 绑定  │
        │  (Tauri)   │   │  (浏览器)     │  │ (Android)   │
        └─────┬─────┘   └──────┬──────┘  └──────┬──────┘
              │                │                │
        ┌─────▼─────┐   ┌──────▼──────┐  ┌──────▼──────┐
        │ 桌面客户端  │   │   Web 前端   │  │  安卓 App   │
        │ React+TS   │   │  React+TS   │  │  Kotlin     │
        └───────────┘   └─────────────┘  └─────────────┘
              │                │                │
              └────────────────┴────────────────┘
                               │
                        ┌──────▼──────┐
                        │  pm-server  │  ← 只存密文
                        └─────────────┘
```

**三条不可违反的规则：**

1. `pm-crypto` 是唯一的加密实现。任何一端都不许自己写一份。
2. `pm-crypto` 的测试向量**必须被三端同时验证**。桌面跑 Rust 测试、Web 跑 WASM 测试、安卓跑 instrumented test，三者输出必须逐字节相同。
3. `pm-core`（模型/解析/打码/搜索）同样共享：桌面与 Web 用 WASM，安卓用 uniffi。

---

## 3. Web 端安全加固（这是全项目最脆弱的一环）

浏览器环境天然不信任：页面里可能混入别的脚本、用户装了能读 DOM 的扩展、XSS 一旦成立密钥就被读走。

### 3.1 必须做到的六条

| # | 措施 | 原因 |
|---|---|---|
| W1 | **严格 CSP**：`default-src 'self'; script-src 'self'; connect-src 'self'; img-src 'self' data:; frame-ancestors 'none'; base-uri 'none'; object-src 'none'` | 阻断外部脚本与内联执行，XSS 难以利用 |
| W2 | **禁止任何第三方 JS/CSS/字体**，不用 CDN，全部本地打包 | 减少供应链攻击面 |
| W3 | **卡片内容一律 `textContent` 渲染**，全项目禁止 `innerHTML` / `dangerouslySetInnerHTML`（ESLint 规则强制） | 用户粘进来的内容可能含 HTML，一旦渲染就是 XSS |
| W4 | **密钥只驻内存**，不写 `localStorage` / `sessionStorage` / IndexedDB / Cookie；刷新或关闭标签即锁 | 持久化即等于把密钥留在磁盘 |
| W5 | **Web 端不做「记住此设备」**，每次打开必须输主密码 | 浏览器没有可信的安全存储 |
| W6 | 服务端下发 `X-Content-Type-Options: nosniff`、`Referrer-Policy: no-referrer`、`Permissions-Policy` 关闭无关能力 | 纵深防御 |

### 3.2 已知但无法消除的风险（要在用户手册里写明）

- 浏览器扩展可以读取页面 DOM 与剪贴板。
- 若设备本身中毒，浏览器内的密钥同样可被窃取。
- **结论：Web 端适合「临时在别人电脑上查一下密码」，不适合作为日常主力入口。** 这条要如实告诉用户，而不是假装安全。

### 3.3 Web 端的内存策略

- 解锁后 `enc_key`、`sk`、`space_key` 存在 WASM 线性内存中，JS 侧拿不到（只在 WASM 内使用）。
- 明文卡片数据**必须回到 JS 才能渲染**——这是 Web 端无法回避的弱点（WASM 不能直接画 UI）。
- 因此 Web 端的定位就是「低风险操作」，渲染层泄露可接受；高危操作不在这端。

---

## 4. WASM 构建要点

| 项 | 结论 |
|---|---|
| 目标 | `wasm32-unknown-unknown`，用 `wasm-bindgen` 导出 |
| 依赖兼容性 | `argon2` / `chacha20poly1305` / `x25519-dalek` / `hkdf` 均为纯 Rust，WASM 可用 |
| 随机源 | `getrandom` 需开 `js` feature（用 `crypto.getRandomValues`） |
| 内存 | Argon2id 需 64 MiB，WASM 线性内存上限 4 GiB，足够；但**首次派生约 1~2 秒**，UI 必须有进度提示 |
| 体积 | 预估 300~600 KB（wasm），可接受；用 `wasm-opt -Oz` 压缩 |
| 测试 | WASM 测试跑在 Node 或 Playwright 里，**必须与原生 Rust 测试共用同一份 vectors.json** |

---

## 5. 安卓端要点

| 项 | 结论 |
|---|---|
| 语言 | Kotlin + Jetpack Compose |
| 绑定 | uniffi-rs 生成 Kotlin 绑定，直接调用 `pm-crypto` / `pm-core` |
| 安全存储 | Android Keystore 保存「设备解锁密钥」，绝不存主密码或 `enc_key` 明文 |
| 生物识别 | 可选，用于替代每次输入主密码解锁本地缓存 |
| 剪贴板 | Android 10+ 限制后台读剪贴板，复制后 30 秒清除靠前台 Service 实现 |
| 离线 | 只读缓存，与桌面端一致的加密 `cache.pmenc` |
| 签名 | **自签名 keystore，必须固定**，否则升级无法覆盖安装 |

---

## 6. 构建产物

| 端 | 产物 | 平台 | 说明 |
|---|---|---|---|
| 服务端 | Docker 镜像 `miaochi/mimaguanli` | linux/amd64 | 内含 Web 静态文件（同源托管） |
| 桌面 macOS | `.dmg`（universal） | darwin-arm64 + x86_64 | ad-hoc 签名兜底 |
| 桌面 Windows | `.msi` | x86_64 | 未签名可装，Defender 可能提示 |
| 安卓 | `.apk` | arm64-v8a + armeabi-v7a | 自签名 |
| Web | 静态文件 | — | **不打成独立镜像**，由 `pm-app` 托管在 `/` |

> Web 端不单独部署，是为了保证**同源**。同源意味着：无 CORS、无独立证书、无额外容器、Portainer 堆栈不变复杂。

---

## 7. Web 端的 API 复用

Web 端与桌面端使用**完全相同**的 `/api/v1`。差异只在客户端行为：

| 差异点 | 桌面 | Web |
|---|---|---|
| `device` 字段 | 真实设备信息 | 传 `web` + 浏览器 |
| 「记住此设备」 | 支持 | **不支持**，服务端拒绝存储 |
| 会话有效期 | 12 小时 | **建议 2 小时**（浏览器环境更易泄露） |
| 危险操作 | 允许 | 服务端按 `device.type=web` **直接拒绝**（不是靠前端隐藏按钮） |

> 最后一条是关键：**Web 端能不能做高危操作，由服务端拒绝，不由前端藏按钮。** 前端隐藏只是体验，服务端拒绝才是安全。

---

## 8. 域名规划（用户已确认：Web 用独立域名）

| 用途 | 域名 | 反代目标 |
|---|---|---|
| 桌面 / 安卓 API | `https://app.bonnei.com/api/v1` | `pm-app:8080` |
| **Web 端（页面 + 自己的 API）** | `https://mima.bonnei.com/` 与 `/api/v1` | **同一个** `pm-app:8080` |

### 8.1 为什么这样就没有 CORS

两个域名都指向**同一个 `pm-app` 容器**。Web 端浏览器访问的是 `mima.bonnei.com`，它发起的 API 请求打到 `mima.bonnei.com/api/v1`——**页面与请求同源**，同源策略根本不触发，不需要 `Access-Control-*` 任何配置。

桌面端和安卓是原生 HTTP 客户端，不受同源策略约束，用 `app.bonnei.com` 直连即可。

**结论：不需要在服务端开 CORS。** 如果有人发现需要 CORS，说明域名规划错了。

### 8.2 服务端是否需要校验 Host

- 默认：**不校验**（两个域名都要能进）。
- 可选加固：`PM_ALLOWED_HOSTS` 环境变量做白名单，防止 Host 头注入。第一版建议开启，值为 `app.bonnei.com,mima.bonnei.com`。

### 8.3 证书必须先升级（阻塞项）

现有证书 `CN=app.bonnei.com`，**单域名、无通配符**。加入 `mima.bonnei.com` 之前必须重新签发，否则浏览器报证书不匹配，Web 端直接不可用。

运维侧操作（二选一）：

```bash
# 方式一：多域名（推荐，证书紧凑）
acme.sh --issue --server letsencrypt \
  -d app.bonnei.com -d mima.bonnei.com \
  --dns dns_dp --dnssleep 15

# 方式二：通配符（以后加域名免再签）
acme.sh --issue --server letsencrypt \
  -d '*.bonnei.com' -d bonnei.com \
  --dns dns_dp --dnssleep 15
```

同时需要：
1. DNS 增加 `mima` 的解析（WG 内网 DNS 指向 `192.168.2.10`；公网 DNS 按现有方案）
2. Caddy 增加一个 site block（见 09 §4.2）
