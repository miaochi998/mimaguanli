# 项目持久记忆 Project Memory

> 本文件由 dsh-memoir 插件维护：记录本项目历次会话的工作归纳、经验教训与行动指南，
> 作为未来 AGENTS 接手本项目时的行动指南；它是人类可读的投影，不是 system prompt 的完整注入内容。
> 新会话只注入有界的 Hot Memory，完整历史通过 memoir_read 按需检索。

## 工作记录 Work Log

- [2026-11-30 16:22] [工作记录] 密码管理应用项目起点：交接文档已读，定位=团队加密记事本 — 项目 /Volumes/zhangchi/Development/project/mimaguanli 的起点记录，仅有 docs/密码管理应用-产品设计交接-20261130.md（274行）。

背景：电商公司多店铺（支付宝/微信/抖音/快手/小红书/视频号/网商银行等），账号现记录在 Word/Excel/飞书里；曾部署跑通 Vaultwarden，但用户判定「完全不是想要的软件」，放弃自研。
定位：团队共用的「加密记事本 + 共享 + 秒级搜索」，不是通用密码管理器。核心是安全与搜索，不做浏览器插件。

⚠️ 已知修正（2026-11-30 晚）：本条原写「不做网页版」，已被用户推翻——Web 端已纳入范围，定位为轻量端（登录/搜索/看卡片/复制/粘贴建卡），高危操作只在桌面端且由服务端拒绝。详见 docs/08 与后续 work 记录。

文档已明确的骨架（方向已被采纳）：
- 安全：端到端加密/零知识，客户端加密后上传，服务器只存密文 + 公钥 + 被加密的空间密钥 + 审计元数据。密码学基线 Argon2id + XChaCha20-Poly1305 + X25519。
- 模型：空间 Space → 成员 Member → 卡片 Item。
- 端：三端（桌面 Tauri 2 / Web WASM / 安卓 Kotlin+uniffi），共享同一份 pm-crypto；内外网走「内网 HTTPS + LE 真证书 + DNS-01」；Docker 部署生产服务器。
- 纪律：离线保存恢复码、主密码不可找回、默认不放导出。

该轮未写任何代码，产出仅为对文档的分析与待拍板问题。
- [2026-11-30 16:39] [工作记录] 项目重大决策定稿：9人单管理员/外网走WG/粘贴建卡/不做导入 — 回合 5 用户确认的全部决策（已定稿，后续设计按此执行）：

人数与权限
- 总人数 9 人，管理员仅 1 人且为使用者本人。
- 管理员默认可以查看所有空间的密码，接受以此为前提；不以技术阻断，改用审计追溯约束。
- 因此权限模型可简化为：管理员自动持有全部空间密钥封装，无需「管理员是否加入某空间」开关。

访问形态
- 外网必须可用。沿用交接文档第 9 节 WG 方案（内网 DNS + 电脑 hosts + 手机 WG + DNS-01 LE 真证书），明确不上国内云、不暴露应用 443 到公网。
- 网络环境已确认：真公网 IP、DDNS 在用、51820/UDP 可达。
- 服务器与部署统归服务器运维 AI 负责，本项目侧不碰。

产品形态
- 认可「不做字段表单，只做粘贴建卡」。
- 存量数据不做导入功能，靠用户自行逐步迁移（格式混杂：TXT/Word/Excel/其他小工具，条数不确定）。
- 由此推论：「粘贴即建卡」升级为 P0 硬约束，而不是可选优化——迁移靠自愿时，录入速度决定产品存亡。

本轮产出
- docs/运维提问单-网络环境.html：给运维 AI 的 30 问提问单（A访问路径/B证书/C反代行为/D认证与限速/E运行时与交付/F可靠性与安全边界），带一键复制按钮，已 present。
- 未写任何应用代码。
- [2026-11-30 19:41] [工作记录] 设计阶段完成：docs 下 7 份文档（01~07 + README） — 回合 7 完成设计阶段，产出 docs/ 下 7 份文档（未写代码）：
- README.md（索引 + 一页读懂）
- 01-决策与范围.md（8 个待拍板问题的答案、MVP 边界、不做什么、已承认的 4 项残余风险、与交接文档的 4 处差异）
- 02-数据模型.md（服务端 SQLite 密文库完整 DDL、seq 同步游标、客户端内存模型、容量估算）
- 03-安全与密钥体系.md（威胁模型 T1~T10、密钥层级、密码学参数契约、注册/登录/空间密钥 ECIES 封装/恢复码/离职轮换/本地缓存/剪贴板）
- 04-REST-API.md（40 个端点、错误码表、10MiB 与 60s 限额下的分页策略、重试退避）
- 05-页面清单与交互.md（页面清单、主界面线框、粘贴解析状态机、打码规则表、搜索规则、快捷键、空态）
- 06-技术选型与工程计划.md（选型与否决理由、仓库结构、Dockerfile 交付、27 人天里程碑、风险 R1~R7）
- 07-运维对接确认单.md（容器启动契约、环境变量、数据目录与备份恢复、Q1~Q10）

8 个问题最终答案：9人1管理员（本人）；空间级权限（只读/可写）+管理员全局；字段隐藏为纯 UI 防偷看；外网必须可用走 WG；桌面优先、安卓 v2 只读；审计做但只用于追溯；导出默认禁止（唯一例外是离职轮换后的改密清单，只含账号标识不含密码）；服务器 192.168.2.10。

运维侧（回合 7 收到）给出的硬环境事实：.10 为 Debian 13 / x86_64 / 8 线程 / 31G / 906G NVMe；容器栈 pm（pm-caddy 443、pm-acme DNS-01、pm-dns CoreDNS）；证书 LE CN=app.bonnei.com 有效期至 2027-02-28，单域名；仅 WG 可达、不做公网 443；容器名必须 pm-app、加入 pm_pm-net、监听 8080；数据目录 /srv/pm/data；镜像 linux/amd64；**开发者不能拿 SSH**，交付只能是 docker save tar 或 Dockerfile 由运维构建（.10:5000 只读不可 push）；反代 10 MiB 请求体、60s 超时、无 UA 过滤/WAF/限速；503 带 Retry-After 60、502 后 5s 退避 3 次；容器重启有 2~5s 502；无 UPS、无 4G 备用链路。
- [2026-11-30 20:07] [工作记录] 需求变更定稿：Web+桌面+安卓三端，取消测试服务器直上生产 — 2026-11-30 晚需求变更并已定稿落地（文档 01/06/08/09/README/AGENTS 均已更新，commit dcc7d14 已推送）：

用户新增要求：
- 需要 Web 端 + macOS + Windows + 安卓四端（原只定桌面优先、安卓 v2 只读）
- Web 端范围由用户选定：「轻量查看 + 建卡」（登录、搜索、看卡片、复制密码、粘贴建卡）；成员管理、密钥轮换、TOTP、改主密码只在桌面端，且**由服务端按 device.type=web 拒绝，不靠前端藏按钮**
- 取消测试服务器：开发环境验证后直接部署生产
- 发版自动编译（GitHub Releases）+ 镜像自动推送 DockerHub；两端服务器均用 Portainer 堆栈
- 开发规则四条已固化为仓库 AGENTS.md：文档先行、每项交付双重审查、每阶段必测（Web 必须 Playwright 真实浏览器）、规则级经验即时回写

已确认的环境与账号事实：
- 本机工具链齐全：git 2.52 / gh 2.83（已登录 miaochi998，ssh 协议）/ docker 29.8 + buildx / rust 1.99 / node 24 / pnpm 10 / Xcode，macOS 27.2.1 arm64
- GitHub 私有仓库已建并推送：miaochi998/mimaguanli
- DockerHub 账号：miaochi（仓库 miaochi/mimaguanli，首次 push 自动创建）
- Secret：DOCKERHUB_USERNAME 已由我设为 miaochi；DOCKERHUB_TOKEN 待用户自行 `gh secret set DOCKERHUB_TOKEN` 交互输入（我不应看到 token）
- 用户确认 macOS 本机已放开非市场应用安装；仍用 ad-hoc 签名（codesign -s -）兜底

架构结论：
- pm-crypto 一份实现三种绑定：Tauri 原生 / WASM（浏览器）/ uniffi（安卓）。三端必须共用同一份 vectors.json，CI 里 WASM 测试与原生测试须同时绿（风险 R9 实现漂移）
- Web 端不单独部署，静态文件打进 pm-app 镜像，`/` 静态 + `/api/v1` API 同源，免 CORS 免额外容器
- 里程碑 10 个共 43 人天（原 27）；先做 M1~M5+M8 约 24 人天即可让桌面端先上线

未完成/待办：
- DockerHub token 未配（用户侧操作）
- 运维 Q1~Q5 未确认：源码如何送达 .10（无 SSH）、/srv/pm/data 权限与 uid=10001、能否设 TZ、.10 上 docker build 能否访问 crates.io、Caddy 是否已配 reverse_proxy pm-app:8080
- 未写任何应用代码；下一步 M1 密码学地基（pm-crypto + 测试向量）
- [2026-11-30 20:15] [工作记录] M1 完成：pm-crypto 30 项测试全绿，CI 通过 — 回合 10 完成 M1 密码学地基，commit fe942c6 已推送，GitHub Actions 两个 job 全绿。

交付：crates/pm-crypto（v0.1.0）
- kdf.rs：Argon2id（m=65536KiB/t=3/p=1）派生 MK + HKDF-SHA256 六种用途隔离（auth/enc/cache/recovery/recovery-proof/spacekey-kek）
- aead.rs：XChaCha20-Poly1305，统一封装头 version(1)||nonce(24)||ciphertext+tag；提供 seal/open（带头）与 seal_raw/open_raw（裸，供 wrap 用）
- wrap.rs：空间密钥 ECIES 封装，blob = version||eph_pk(32)||nonce(24)||ct(48)，WRAP_LEN=105
- keypair.rs：X25519 密钥对与 ECDH
- aad.rs：AAD 用 2 字节长度前缀构造，消除拼接歧义
- examples/gen_vectors.rs：生成跨端测试向量
- tests/vectors.rs + tests/vectors.json：跨端一致性契约

测试：24 单元 + 5 向量 + 1 doctest = 30 项全绿。CI：fmt + clippy -D warnings + test + innerHTML 安全门禁，全部通过。

双重审查产出（真实修复，非走过场）：
1. aead::open_raw 对「短于 TAG_LEN」的输入返回 DecryptFailed，语义错误——这种情况是数据损坏/版本错乱（MalformedCiphertext），只有长度合法而认证失败才可能是攻击。已区分。
2. AAD 前缀与 HKDF info 原先共用字符串（pm/spacekey/v1 同时作派生标签和认证前缀）。这种混用不会报错，只会悄悄削弱认证。已拆为 pm/spacekey-aad/v1 与 pm/recovery-blob/v1，并同步修正 docs/03 §3.2。

环境事实补充：DockerHub token secret 已由用户配置成功；用户已在 macOS 上开启允许任何来源并执行 sudo spctl --master-disable；Web 端确定使用独立域名 mima.bonnei.com。
- [2026-11-30 20:25] [工作记录] M2 完成：服务端骨架 11 张表 + 认证链路，21 测试全绿 — 回合 12 完成 M2 服务端骨架，commit 97b791b 已推送，CI 通过。

交付：crates/pm-server
- config：环境变量（PM_DATA_DIR / PM_LISTEN_ADDR / PM_LOG_LEVEL / PM_LOG_FORMAT / PM_WEB_DIR / PM_SESSION_TTL_HOURS / PM_ALLOWED_HOSTS）
- db：SQLite WAL + 11 张表完整 schema + PRAGMA user_version 迁移 + next_seq/current_seq 全局序号
- error：与 docs/04 §0.3 一致的错误契约（code/message/retry_after）
- routes/auth：prelogin / register / login / logout / me
- 安全实现：auth_key 与 recovery_proof 服务端 Argon2id 二次哈希；token 32B 仅存 SHA-256；会话固定 12 小时不滑动；账号与 IP 各「连续 5 次失败锁 15 分钟」；prelogin 对未注册邮箱返回假盐防枚举；登录成功与失败均写审计（含 UA）
- lib + bin 拆分，集成测试可复用 build_router
- Web 静态文件同源托管（tower-http ServeDir，M6 启用）
- Host 头白名单中间件

测试：7 单元 + 14 集成 = 21 项全绿。集成测试用 tower oneshot 打真实 HTTP 路由（注入 ConnectInfo 以满足 login 的 IP 限速需求）。真实进程亦用 curl 端到端验证通过。

双重审查修复三处实质问题：kdf_params 未校验强度（见 lessons）、enc_master_for_recovery 未查长度、登录失败未写审计。可优化项：me 重复用户查询字段映射，抽出 USER_COLUMNS + map_user_row。

文档同步（先改文档后改代码，遵守规则 1）：docs/03 §5 会话「滑动续期」改为「固定 12 小时」；§11 登录限速描述改为失败计数锁定。
- [2026-12-01 09:08] [工作记录] M3 完成：空间/成员/卡片/同步/轮换/审计，32 测试全绿 — 回合 14 完成 M3 服务端业务，commit 9971de3 已推送，CI 通过。

交付（crates/pm-server 新增四个路由模块）：
- spaces.rs：空间创建（仅管理员 + UUID 校验）/改名（乐观锁 base_seq）/软删除/列表；成员授权、改角色、撤权（只写 revoked_at + 新 seq，不删行）；密钥轮换四步事务（begin 锁定并清除 item_history → items 分片 ≤100 条 → members 重分发 → commit / abort）
- items.rs：卡片创建（幂等）、更新（乐观锁 409 并带回 server_blob_enc 供用户对比）、删除（软删 + 清历史）、历史版本（保留最近 20 条）
- sync.rs：/sync/changes 四类实体 + next_seq + has_more（每类各 limit，共用游标）；/sync/state；/sync/stream SSE（5s 探测序号、30s 心跳）
- audit.rs：管理员查询（from/to/actor/space/item 过滤 + 分页）+ 客户端上报（白名单 view.secret / copy.secret）
- users.rs：管理员创建成员（复用 KDF 强度校验与二次哈希）、启停（停用即作废全部 session）

测试：7 单元 + 14 认证集成 + 11 空间/卡片/同步集成 = 32 项。测试辅助抽到 tests/common/mod.rs（TestApp/send/post_json/put_json/patch_json/post_auth/get_with_token/delete_with_token/register_body/login_body_for/setup/setup_logged_in/create_member/create_space/create_item）。

双重审查修复（严重）：轮换 commit 只校验卡片 key_version，未校验成员 key_version。若先 commit 而成员仍持旧封装，他解不开任何新数据，而服务端数据完整、状态正常、无错误日志——属静默损坏。已补「仍有成员 key_version < new_key_version 则 409」校验。

服务端完成度：33/40 端点。未做（均 P1）recover、change-password、TOTP 三接口、users reset。
- [2026-12-01 10:47] [工作记录] M4 完成：pm-core + pm-client-core，114 测试全绿 — 回合 16 完成 M4 客户端核心，commit 59148a6 已推送，CI 通过。

新增 crates/pm-core（纯逻辑、无 IO，可被桌面/WASM/安卓复用）：
- model.rs：Space / Item / Field / Role；Field 带 section: Option<String> 以容纳「一张卡挂多个子项」（同名「登录密码」分属不同分组）
- parse.rs：粘贴解析状态机。半角+全角冒号；首个非空无冒号行=标题；前有空行的短行=分组；`标签:值`=字段；裸邮箱/手机/长数字=匿名字段；其余保留在 leftover。类型推断顺序：标签明说密码 → 值像手机/邮箱（值优先于标签）→ 标签关键词 → 值像账号。
- mask.rs：密码固定 8 星不泄露长度；手机/账号前3后2（字符数 < 6 全遮）；邮箱保留首字母+域名；敏感前1后1；全部按 chars() 计而非字节
- search.rs：normalize（小写+全角转半角+压缩空白）、initials（pinyin crate 首字母）、多词 AND、标题命中 100 分 / 正文 10 分

新增 crates/pm-client-core：
- vault.rs：Session::unlock（主密码→Argon2id→MK→HKDF→enc_key→解私钥→逐个解空间密钥）、encrypt_item/decrypt_item（AAD 绑定 space_id+item_id+key_version）、apply_sync（严格顺序：成员→空间→卡片→墓碑）、被撤权立即清空该空间全部明文与密钥；所有密钥包在 Zeroizing 中
- cache.rs：加密缓存，原子写（写 .tmp 再 rename），缓存不含任何空间密钥
- wire.rs：ItemPlain 带版本号，raw 逐字保存

测试：pm-core 34 + pm-client-core 18；全 workspace 累计 114 项。

新增 examples/demo.rs：真实样本演示解析→打码→加密→搜索→缓存，已实际运行验证输出正确（密文不含明文、两个登录密码正确分组、拼音首字母可搜）。

双重审查修复：infer_kind 里「法定代表人」不含「法人」子串导致法人字段不打码（见 lessons）。
- [2026-12-01 11:24] [工作记录] M5 完成：Tauri 2 + React 桌面端跑通，含真实服务端联调测试 — 回合 18 完成 M5 桌面端，commits 7ac0dde + CI 修正已推送，CI 三 job 全绿。

交付 apps/desktop（Tauri 2 + React 18 + TS + Vite）：
- 解锁页（邮箱 + 主密码 + 可展开的服务器设置，Argon2id 计算期间有提示文案）
- 主界面（搜索框自动聚焦、空间侧栏、结果列表显示打码后的关键字段与空间徽标）
- 卡片详情（按分组展示、点眼睛 reveal 明文且每次写审计、单字段复制、原始文本区）
- 粘贴新建（实时预览解析结果，原文一字不改）
- 后端 10 个 Tauri command：app_prelogin/app_login/app_logout/app_session/app_search/
  app_item_detail/app_reveal/app_create_item/app_parse_preview/app_sync
- 密钥全部留在 Rust 侧，前端只拿到已打码的展示模型
- 图标用 Pillow 脚本生成源图后 `pnpm tauri icon` 出全套（含 icns/ico）

端到端联调测试（crates/pm-client-core/tests/e2e_server.rs）：
真实 spawn target/debug/pm-server 进程 + 真实 HTTP，跑通
注册→登录→建空间→建卡→GET /sync/changes→Session::unlock→apply_sync→解密→解析→打码。
这是唯一能发现「两边各自单测都过但协议对不上」的手段。

验证：clippy --workspace -D warnings 零问题；115 项测试全绿；vite build 151KB/gzip 49KB；
Tauri 应用实际启动窗口正常；Playwright 打开页面验证了解锁页渲染、表单填写后按钮启用、
服务器设置展开。

CI 调整：新增 web job（pnpm install → tsc --noEmit → vite build）；Rust job 改为
`cargo clippy/test --workspace --exclude pm-desktop`，并显式 `cargo build -p pm-server`
保证 e2e 测试能 spawn 到二进制。
- [2026-12-01 11:54] [工作记录] M6 完成：WASM 加密 + Web 全流程跑通，含安全漏洞修复 — 回合 20 完成 M6 Web 端，commit 9f61459 已推送，CI 三 job 全绿。

交付 crates/pm-wasm（wasm-bindgen）：
- pre_derive：一次 Argon2id 产出 auth_key/enc_key/cache_key（避免登录与解锁各算一次）
- unlock_with_preauth / WebVault：search / detail / reveal / encrypt_item / prepare_space
- make_register_material：初始化全部密钥材料 + base32 恢复码
- parse_preview：本地解析预览
- crate 配置要点：uuid 需 js feature、getrandom 需 js feature、wasm-opt 需显式
  --enable-bulk-memory/--enable-nontrapping-float-to-int

交付 apps/web：
- 自动识别未初始化（GET /auth/status）→ 创建管理员 → 恢复码展示与强制确认 → 自动登录
- 解锁页 / 主界面 / 详情 / 粘贴新建，Workspace.tsx 与桌面端完全共用
- 严格 CSP（script-src 'self'、wasm-unsafe-eval、frame-ancestors none、form-action none）
- 不持久化任何密钥，刷新即锁
- 产物：WASM 636KB + JS 168KB(gzip 55KB)

新增 crates/pm-client-core/src/view.rs：展示模型与打码规则抽到公共层，桌面/Web 共用。

服务端调整：
- GET /auth/status（前端据此显示「创建管理员」还是登录页）
- register 支持客户端指定 user id（客户端需先拿它构造 recovery AAD）
- create_space 放开 Web 端限制（原设计把它归为高危，会让纯 Web 用户无法起步）

Playwright 真实浏览器 E2E（vite 5173 + 本地 pm-server 18080 + 真实 WASM）：
首次使用→建管理员→恢复码→自动登录→建空间→粘贴真实样本→解析预览(4+3+5)→
保存→列表→详情→reveal 明文，全流程通过。

双重审查修复（安全）：详情页「原始文本」区直接渲染 raw_text，两个登录密码明文可见，
所有字段级打码失效。已改为默认折叠 + 显式「显示原文」，两端同步。
另修复阻断性缺口：无空间时无法建卡，补 POST /spaces 与两端「新建空间」入口。
- [2026-12-01 15:20] [工作记录] M7 完成：安卓端 uniffi + Compose，模拟器实机验证通过 — 回合 22 完成 M7 安卓端，commit 0d84f62 + 工具链固定已推送，CI 绿。已在 Android 16 模拟器（Medium_Phone_API_36.1，arm64-v8a）实机验证。

交付 crates/pm-mobile（uniffi 0.28 绑定）：
- MobileVault：unlock（构造函数）/ applySync / search / detail / reveal / encryptItem /
  spaceKeyVersion / sessionInfo / setIdentity / lastSeq / itemCount
- 顶层函数：deriveAuthKey、parsePreview、prepareSpace
- MobileError 用 uniffi::Error + thiserror，Kotlin 侧拿到结构化异常
- 密钥全在 Rust 侧，Kotlin 只拿已打码的展示模型

交付 apps/android（Kotlin + Jetpack Compose，minSdk 26 / compileSdk 34）：
- 解锁页（邮箱/主密码/服务器可改，Argon2id 在 Dispatchers.IO）
- 主列表（搜索框、空间 FilterChip、卡片列表显示打码预览、FAB 新建）
- 详情 AlertDialog（分组、点「看」显明文并上报审计、复制、原文默认折叠）
- 粘贴新建（本地实时解析预览）、新建空间
- network_security_config 仅为 10.0.2.2/localhost 放行明文，生产域名仍强制 HTTPS

实机验证结果：APK 13MB 安装成功、启动无崩溃、用本地服务端登录成功、
同步拉到卡片、解密出空间名「财务」与标题、打码正确（999****************99、法定代表人 **）。

构建产物不入库：jniLibs/、uniffi 生成的 Kotlin、build/、local.properties 均已在 .gitignore。
构建流程记录在 docs/10-安卓端.md。
- [2026-12-01 16:18] [工作记录] M8 完成：发布流水线 + 镜像实跑验证（Web 与 API 同源单容器） — 回合 24 完成 M8 CI/CD，已推送，CI 绿。

交付：
- `.github/workflows/release.yml`（tag v* 触发）：docker job 用 buildx 构建 linux/amd64
  镜像（内含 Web 静态）推 DockerHub 两个 tag；desktop-macos（macos-14，universal dmg）；
  desktop-windows（windows-latest，msi）；android（ubuntu + NDK + cargo-ndk，三 ABI APK）；
  release job 汇总产物建 GitHub Release 并写签名/打开方式说明
- `docker/Dockerfile` 四阶段：wasm-builder（wasm-pack）→ web-builder（vite）→
  server-builder（cargo）→ debian-slim 运行时（非 root uid 10001、HEALTHCHECK、
  PM_ALLOWED_HOSTS 预设、TZ）
- `docker/docker-compose.yml`：Portainer 独立堆栈 + external network pm_pm-net
  （更新应用不重启 Caddy/ACME/CoreDNS），镜像用固定版本号
- `scripts/set-version.sh`：注入 Cargo.toml / 两个 package.json / tauri.conf.json /
  build.gradle.kts（versionCode 按主次补丁换算，已验证 0.2.0 → 200）
- `CHANGELOG.md`、`.dockerignore`

镜像实跑验证（本地 arm64 构建）：容器 15s healthy；/healthz ok；GET / 返回 Web
index.html（含严格 CSP）；/api/v1/auth/status 正常；静态产物 js 169K + css 5.4K +
wasm 625K，WASM 可经 HTTP 加载；镜像 157MB。Web 与 API 同源托管在单容器内成立。

踩坑：pnpm 的 minimumReleaseAge 策略导致 Docker 中 `pnpm install --frozen-lockfile`
失败（拒绝刚发布的上游 rollup 包），本地未开启该策略故不复现。已加
`--config.minimum-release-age=0` 并在两个 package.json 固定 packageManager 版本。

验证策略：开发机 arm64，buildx 构建 amd64 需 qemu，Rust 编译 20 分钟无进展。
改为本地用原生架构验证 Dockerfile 逻辑（COPY 路径/构建链/二进制能否起），
amd64 的正确性交给原生 x86 的 CI。已写入 docs/09 §9.2。
- [2026-12-01 22:34] [工作记录] v0.1.0 发布：DockerHub 镜像 + Windows MSI + Android APK，macOS 本地出包 — 回合 26 完成 v0.1.0 首次发布，并产出一份 14 问的部署阶段运维提问单。

发布结果：
- DockerHub：miaochi/mimaguanli:v0.1.0 与 latest（压缩 32MB）
- GitHub Release v0.1.0：Windows MSI 3.4MB + Android APK 13.7MB
- macOS universal dmg 6MB 本地构建完成，放在仓库 dist/ 下（上传 GitHub 因本机网络超时未成功）
- 仓库内新文件：docs/运维对接-部署阶段.html（带一键复制按钮）

release workflow 修复三处：
1. 安卓 job 弃用 android-actions/setup-android@v3（在 runner 上失败），改用 runner 预装 SDK，
   无预装 NDK 时才用 sdkmanager 安装
2. 下游 job 加 `if: ${{ always() }}`：needs 里任一 job 失败（哪怕它 continue-on-error: true）
   默认会让下游被 skip，导致上一轮 Release 整个没建
3. 各构建 job 改用 softprops/action-gh-release 直接上传，并显式声明 permissions: contents: write；
   去掉 actions/download-artifact 中转（该步骤连续 5 次重试失败）

环境事实：私有仓库 + free 账户下 macOS runner 不可用（job 立即 cancelled）。
macOS 产物改为本地构建。

## 经验教训 Lessons Learned

- [2026-11-30 16:22] [经验教训] 密码记事本类项目的四条关键判断（形态/攻击面/选型/搜索） — 1. 产品形态：交接文档 5.1 的「卡片→扁平字段列表」模型与真实记录（2.2 节一张卡挂银行账户+邮箱+抖音，两个「登录密码」语义不同）不兼容。建议改为：卡片=标题+自由正文（照原样粘贴），结构由客户端本地启发式解析成字段（仅用于打码/字段级搜索/字段级历史），解析在本地不破坏零知识。该模型同时解决 P0 的存量数据迁移（整段粘贴即可）。

2. 零知识防护的是「服务器整机被控」，不是最常见的「备份库泄露」（后者服务端普通加密即可扛）。它把攻击面整体搬到客户端，而文档对客户端防护过薄。四个真软肋：元数据是否加密（空间名/字段名/卡片数不加密=攻击者免解密就画出账号地图）；零知识下审计只能追溯、挡不住恶意员工（客户端可不上报），不可向用户承诺「审计能防泄密」；离职只轮换空间密钥不够，旧手机里的旧密码仍在，必须配套全员强制改密一次；本地缓存「解锁后明文存活多久/记住此设备=钥匙串留解封钥」必须设计。

3. 选型：桌面 Tauri 2 可以；安卓押 Tauri 2 不可取（移动端未成熟，Keystore/生物识别/剪贴板/后台同步坑多）。方案：crypto+sync+search 抽成独立 Rust core crate，桌面 Tauri 2 调用、安卓 Kotlin 原生 + uniffi 绑定同一 core。加密逻辑单份、可测、两端一致。

4. 搜索：不要上 SQLite FTS5（默认分词器对中文不分词）；数据量几百~几千条，全量本地解密后内存 substring 匹配 + 拼音首字母即可毫秒级。

适用范围：团队 5~20 人、非互联网公司、凭据型数据量千级；不适用于超大规模或多租户 SaaS。
- [2026-11-30 16:39] [经验教训] WireGuard 内网方案六条实施要点（CGNAT/DDNS/On-Demand/不做pinning） — 「内网自建 + WireGuard 对外」方案的实施要点与陷阱（本方案已定，供后续部署与客户端设计复用）：

1. 一票否决项是 CGNAT，不是动态 IP。验证方法：服务器执行 curl -4 ifconfig.co 取公网出口 IP，与路由器 WAN 口 IP 比对；一致才是真公网 IP，不一致说明运营商大内网，WG 永远连不上。另需注意光猫二次 NAT，路由器拿的可能是光猫内网地址。本项目已实测为真公网 IP。

2. 动态公网 IP 必须配 DDNS，且 WireGuard 客户端 endpoint 要填域名而非 IP，否则 IP 一变隧道即断。DNSPod 解析公网 IP 完全正常——交接文档第 9 节那个「DNSPod 不解私网 IP」的坑与此无关，不要混淆。

3. 手机「每次先连 VPN」的摩擦基本可消除：iOS 用 WireGuard 的 On-Demand 规则（公司 Wi-Fi 不分流、其余自动连），Android 用系统「始终开启的 VPN」且 AllowedIPs 只配内网网段（如 192.168.2.0/24），不代理全部流量。真正成本在 9 台设备的初始配置，写一键生成配置的脚本解决。

4. 不要给客户端做证书固定（pinning）。90 天轮换的 LE 证书一旦某次续期出错，pinning 会让所有客户端永久失联，且远程无法修复。这是「看起来更安全、实际更危险」的典型。

5. 本方案的真正命门是那条家宽：断电、断网、光猫重启、运营商干预都会导致全公司查不到密码。9 人公司断一次就会失去信任。硬性配套：每日 VACUUM INTO 加密备份到另一台内网机 + 一份离线副本，并写「服务器不可用时的应急手工解密读取流程」。数据是密文，放哪都不损失安全性。

6. 内网 DNS 只有手机必需（安卓不能改 hosts），电脑加 hosts 即可，少一层依赖少一个故障点。

适用范围：有真公网 IP 的自建内网，规模十人级。若为 CGNAT 或需免维护，则应改为云服务器部署。
- [2026-11-30 19:41] [经验教训] 密码记事本七条核心设计判断（分组模型/整卡加密/轮换删历史/seq游标） — 密码记事本项目的核心设计判断（已验证成立，后续编码须遵守）：

1. 卡片模型必须带「分组（section）」。交接文档的「标题 + 扁平字段列表」装不下真实记录——同一张卡里「登录密码」出现两次且语义不同（银行账户的 vs 抖音号的）。改为 Item{title, raw_text, fields: Vec<Field>}，Field 带 section: Option<String>。fields 是派生数据、不落盘，只存 raw_text，这样解析规则升级后全部历史数据自动受益、无需迁移。

2. 整卡加密优于字段级加密。字段级要维护每字段密钥与 nonce、做 diff，复杂度高；整卡加密后服务端连「这张卡有几个字段」都不知道，元数据泄露更少，历史版本天然是整卡快照。代价是改一个字符重写约 1KB，NVMe 上可忽略。

3. 离职轮换必须连带删除该空间全部 item_history。历史版本用旧空间密钥加密，不删的话离职员工拿旧密钥仍能解开历史密码，轮换等于没做。这是交界文档未覆盖的漏洞。轮换期间空间必须 locked（否则轮换中写入的新卡用旧密钥，永久解不开）。

4. 同步游标用单调递增整数 seq，绝不用 updated_at。客户端时钟不可信，时间戳做游标必然漏数据。删除用软删除 + tombstone（deleted_seq）。

5. 冲突处理不用「最后写入赢」。密码场景覆盖错的代价极高，用乐观锁 base_seq + 409，让用户在两个版本中选择，被丢弃的写入历史。

6. 服务端不得依赖解密接口（连编译期引用都要拦）。这是零知识在代码组织上的落地方式——不是靠约定，是靠依赖图禁止。

7. 加密测试向量是唯一能防「两个实现各自自测通过但互相解不开」的手段，任何加密改动必须重生成向量。

适用范围：千级数据、十人团队、单管理员、桌面优先。数据量上到十万级则应重新评估内存全量解密方案。
- [2026-11-30 20:15] [经验教训] 加密实现四条经验：AAD与HKDF标签不可共用、错误类型必须区分、AAD防歧义、中文标识符无空格 — 加密 crate 实现阶段的四条可复用经验：

1. AAD 前缀与 HKDF info 绝不可共用同一字符串。二者语义完全不同（一个用于认证上下文、一个用于密钥派生），共用不会导致任何报错，只会在某次重构时被误用，静默削弱认证强度。约定：AAD 一律带 `-aad` 或 `-blob` 后缀（pm/spacekey-aad/v1、pm/recovery-blob/v1），HKDF info 保持简短用途名。

2. 解密失败的错误类型必须区分「格式错误」与「认证失败」。密文短于认证标签 = 数据损坏或版本错乱（MalformedCiphertext）；长度合法但认证不过 = 可能是攻击（DecryptFailed）。混为一谈会让线上排障无法判断是「数据坏了」还是「有人在动手脚」。

3. AAD 构造必须防拼接歧义。直接 concat 多字段时 ("ab","c") 与 ("a","bc") 产生相同字节。用 2 字节小端长度前缀逐字段编码，并用单元测试断言这两种情况不相等。

4. Rust 支持 Unicode 标识符，但**标识符内不能有空格**。写中文测试函数名时「每次加密的 nonce 都不同」会被解析成两个 token 导致编译错误。中文函数名必须连写或改用下划线。

另：测试向量的生成器要放在 examples/ 而不是 tests/，用 `cargo run --example gen_vectors > tests/vectors.json` 生成，向量文件必须入库（它是三端契约）。

适用范围：任何需要多端（原生/WASM/移动端）共用加密实现的项目。
- [2026-11-30 20:25] [经验教训] 服务端四条经验：客户端上报的安全参数必须服务端校验、会话别滑动续期、axum集成测试手法、防枚举 — 服务端实现阶段的四条经验（已验证）：

1. 客户端上报的安全参数，服务端必须校验下限。kdf_params（Argon2id 的 m/t/p）由客户端上报、服务端只存不验时，注册传 m=8 就能让 Argon2id 退化为近零成本——弱主密码瞬间可爆破，而所有测试通过、界面正常、日志无异常。这类漏洞的可怕之处是「表面完全正常」。必须服务端硬校验 m>=65536、t>=3、p 范围。适用范围：任何由客户端决定安全参数的协议（KDF 参数、迭代次数、加密套件选择等）。

2. 密码类应用的会话应固定过期，不要滑动续期。「只要在用就永不过期」意味着一个被遗忘的浏览器标签页可以长期保持登录，而用户完全无感。固定 12 小时 + 重新解锁，代价小得多。

3. Rust 集成测试复用 axum 路由的做法：把路由构建放进 lib.rs（pub fn build_router），bin 只做入口。测试用 tower 的 ServiceExt::oneshot 直接打路由，不监听端口。带 ConnectInfo 参数的 handler 需要在测试里手动 `req.extensions_mut().insert(ConnectInfo(addr))`，否则提取失败返回 500。

4. 防御性细节：prelogin 这类「按邮箱查」的接口必须对未注册邮箱返回假数据而非 404，否则可用于枚举公司内谁注册了账号。登录时对不存在的用户也要跑一次等耗时的假验证，避免响应时间泄露账号是否存在。

附带：clippy 的 let_unit_value 会拦住 `let x = ...` 后接 `let _ = x;` 的写法，直接去掉绑定即可。
- [2026-12-01 09:08] [经验教训] 轮换五条经验：commit 必须双校验、轮换期锁定写入、建卡幂等、撤权不删行 — 服务端业务阶段的五条经验：

1. 密钥轮换的 commit 必须同时校验两件事：数据已全部重加密 + 所有未撤销成员已收到新密钥封装。只校验前者会造成静默损坏——服务端数据完整、状态正常、日志无异常，但某个成员打开客户端会看到全部卡片解密失败，而你根本不知道该怀疑谁。这是「看起来一切正常」类缺陷的典型。

2. 轮换期间必须锁定写入（space.locked=1，写请求返回 423）。否则轮换中用旧密钥加密的新卡片，commit 后永久解不开。

3. 卡片创建要幂等：客户端生成 UUID 作为主键 + INSERT OR IGNORE + 冲突时回读已有 seq。网络超时重试才不会产生重复卡片。

4. 撤权不能删行，只写 revoked_at + 分配新 seq。客户端靠这条记录感知「我被踢了」，从而立刻清掉本地明文与空间密钥。删行的话客户端永远不知道。

5. Rust 字节字符串字面量 b"..." 只接受 ASCII，中文必须写成 "中文".as_bytes()，否则编译报 non-ASCII character in byte string literal。

另：集成测试超过两个文件时，立即把辅助抽到 tests/common/mod.rs（配 `mod common;` 与 `#![allow(dead_code)]`），否则复制粘贴会让测试本身成为负债。
- [2026-12-01 10:47] [经验教训] 中文关键词陷阱：「法定代表人」不含「法人」；打码按字符数；宁可少识别不能认错 — 中文文本处理与打码的四条经验：

1. 中文关键词不能想当然地嵌套。实测踩坑：「法定代表人」这五个字是「法·定·代·表·人」，「法」与「人」并不相邻，**它不包含「法人」这个子串**。据此写的 `label.contains("法人")` 对「法定代表人」永远返回 false，结果是法人姓名被当普通文本、完全不打码——不报错、不崩溃，只是静默地少遮了一处。正确写法是同时匹配「法定代表」与「法人」。同类陷阱：「手机号」不含「号码」，「银行账户」不含「账号」。写中文关键词匹配前，先把词拆成单字确认子串关系。

2. 打码必须按字符数（chars().count()）而不是字节数。中文一个字 3 字节，按字节算会得出错误的星号数量与错误的首尾截取位置。

3. 解析器原则：宁可少识别，不能认错。认错字段（把公司名当账号打码、把备注当密码遮掉）会让用户看到莫名其妙的星号并失去信任；不识别只是少了个功能。所有判定都要偏保守。

4. 打码是渲染层行为，绝不写回存储。一旦把打码后的字符串存进库，数据就真丢了。

另（Rust 重复踩点）：中文测试函数名不能含空格；clippy 的 non-snake-case 会拦截含大写缩写的中文标识符（如 `多词_AND_关系` 需改为 `多词_and_关系`）。
- [2026-12-01 11:24] [经验教训] 桌面端三条经验：macOS 大小写不敏感陷阱、Tauri 只能在 mac/win 构建、必须写真实联调测试 — 桌面端开发的三条经验：

1. macOS 文件系统大小写不敏感：`Main.tsx` 与 `main.tsx` 是同一文件，后写的会静默覆盖先写的。症状是「组件编译时报没有导出成员」「页面白屏」，但不会报文件冲突。命名必须避免仅大小写差异（如 App/工作区 用 Workspace.tsx，入口用 entry.tsx）。适用范围：macOS 默认 APFS 配置；Linux 上不会出现，所以这类 bug 可能在 CI 与本地表现不一致。

2. Tauri 只能在 macOS / Windows 构建。Ubuntu 上编译会因缺少 libwebkit2gtk / glib 系统库而失败（报 `failed to run custom build command for glib-sys`）。CI 的 Rust job 必须 `--workspace --exclude pm-desktop`，桌面端产物交给 macOS/Windows runner。

3. 前后端分开实现时，必须写「真实 spawn 服务端进程 + 真实 HTTP」的端到端联调测试。两边各自单测都过，但字段名、base64 编码、AAD 上下文任何一处不一致，只会在联调时炸，且错误通常表现为「解密失败」，无法定位是哪一侧。做法：测试里 Command::spawn 服务端二进制（路径用 CARGO_MANIFEST_DIR 相对定位）、轮询 /healthz 等就绪、跑完整链路、Assert 明文还原。

附带：Tauri 2 的 generate_context! 在编译期要求 icons/icon.png 存在，否则报 `failed to open icon`。用 Pillow 生成一张 1024×1024 源图后执行 `pnpm tauri icon <png>` 可一次生成全套（含 icns/ico/android/ios 各尺寸）。
- [2026-12-01 11:54] [经验教训] Web 端五条经验：原文泄露是打码最隐蔽的失效、高危操作按「是否影响他人」分类、一次派生减半等待 — 打码与 Web 端的五条经验：

1. 「原文泄露」是打码体系最隐蔽的失效方式。打码发生在「字段」这一层，而 raw_text 是绕开字段的整段原始文本。只要有任何一个界面直接渲染原文（详情页的「原始文本」区、搜索结果摘要、导出、复制全部），字段级打码就全部白做——而界面看起来完全正常，不点进去根本发现不了。规则：凡是能拿到 raw_text 的地方，一律默认折叠或遮蔽，展开要用户显式操作。

2. Web 端的「高危操作」分类标准应该是「是否影响他人」，不是「是否写数据」。创建空间只是给自己生成一把新密钥（不涉及他人），可开放；成员管理与密钥轮换涉及他人权限与全空间重加密，必须禁止。按「写操作」一刀切会把产品做到不可用（没有空间就无法建卡）。

3. 浏览器里 Argon2id(64MiB×3) 约 1~2 秒。登录前要它派生 auth_key、解锁时又要它派生 enc_key，各算一次就是 2~4 秒卡顿。解法：一次派生同时产出多个子密钥并传递中间态，用户等待时间直接减半。

4. 功能完整性要在实现后走一遍「全新用户从零开始」的完整路径。M6 做完时 Web 端能登录、能搜索，但登录后是空界面——没有空间就无法建卡，两端都没有创建入口。这类阻断性缺口单看模块测试发现不了，只有真的扮演一个新用户点一遍才会暴露。

5. WASM 工具链的稳定配方（已验证）：`rustup target add wasm32-unknown-unknown` + 官方脚本装 wasm-pack；`uuid` 与 `getrandom` 都要开 `js` feature；新版 Rust 产物需在 Cargo.toml 的 `[package.metadata.wasm-pack.profile.release]` 里显式给 wasm-opt 加 `--enable-bulk-memory --enable-nontrapping-float-to-int`；wasm-bindgen 不支持无 `self` 的关联函数（静态方法要放顶层）；workspace 的 `strip = true` 会导致 target_features 段缺失的警告（不影响构建）。
- [2026-12-01 15:20] [经验教训] 安卓五条经验：compileSdk平台/Gradle版本/NDK 三铁律、uniffi 用 host 库生成绑定、adb 坐标要用 uiautomator dump — 安卓端与跨平台构建的五条经验：

1. Android 构建有三个「看起来无关、实际卡死」的硬约束：
   (a) compileSdk 对应的 platform 必须已安装 —— 本机只有 android-31/33/34/36/37，没有 35，写 35 会直接失败；
   (b) 系统 Gradle 版本可能高于 AGP 支持范围 —— 本机 Gradle 9.2.1，AGP 8.7.3 不支持，必须用 wrapper 固定 8.11.1；
   (c) NDK 路径要么设 ANDROID_NDK_HOME，要么让 cargo-ndk 从 $ANDROID_HOME/ndk 自动找。

2. uniffi 生成 Kotlin 绑定可以从 **host 平台的库**生成（不需要 android 库）：uniffi 只从二进制读元数据。顺序是 cargo build -p pm-mobile（host）→ uniffi-bindgen generate --library target/debug/libpm_mobile.dylib → cargo ndk 交叉编译。这样省一次交叉编译。

3. 「本地 cargo fmt --check 通过、CI 报格式差异」几乎一定是 rustfmt 版本不同。解法：仓库根加 rust-toolchain.toml 固定 channel 与 components，CI 从该版本装工具链。不固定的话每次依赖更新都可能引入无意义的红。

4. 用 adb 自动化测 Android UI 时，**不要靠截图估算坐标**——截图是缩放预览，估出来会偏几百像素，点击落到错误的输入框。正确做法：`adb shell uiautomator dump` 导出 XML，解析 node 的 bounds 得到精确中心点，再 input tap。同理 `input text` 里空格要写 %s。

5. Android 默认禁止明文 HTTP。测试连本地服务端需要 network_security_config.xml，并把 domain 限定在 10.0.2.2 / localhost，生产域名仍然强制 HTTPS——不要把 usesCleartextTraffic 全局打开。
- [2026-12-01 16:18] [经验教训] 构建发布三条经验：pnpm最小发布年龄、跨架构验证分工、镜像必须实跑验证 — 构建与发布的三条经验：

1. pnpm 的 `minimumReleaseAge` 供应链策略会让「lockfile 稍旧」的构建直接失败。症状：本地 `pnpm install` 正常，Docker/CI 里却报某些包「published within the minimumReleaseAge cutoff」而 exit 1。原因是不一定所有环境都关掉了该策略。解法：install 时加 `--config.minimum-release-age=0`，并在 package.json 里用 `packageManager` 字段锁定 pnpm 版本，保证三处行为一致。

2. 开发机架构与被构建镜像架构不同时，不要硬等 qemu 模拟编译。实测 arm64 机器用 buildx 构建 linux/amd64 镜像，Rust 编译 20 分钟无进展。正确分工：**本地用原生架构验证 Dockerfile 逻辑**（COPY 路径对不对、wasm-pack/vite/cargo 能否跑通、二进制能否启动、静态文件是否就位），**架构与平台正确性交给原生 runner 的 CI**。这个分工要写进文档，否则下次又会有人在那里干等。

3. 「镜像构建成功」不等于「镜像能用」。必须 `docker run` 起来再验证：健康检查状态、`/healthz`、静态首页、API 端点、关键静态资源（如 WASM）能否通过 HTTP 加载。这次正是靠实跑才确认「Web 与 API 同源托管在单容器内」这个设计真的成立。

附带：多阶段 Dockerfile 里 `cargo build -p xxx` 仍会解析整个 workspace，因此所有成员的 Cargo.toml 都必须在构建上下文里（.dockerignore 不能把它们裁掉），否则 workspace 解析失败。
- [2026-12-01 22:34] [经验教训] GitHub Actions 五条经验：私有仓库 macOS runner 需付费、needs 失败会传染、上传要 contents:write — GitHub Actions 发布流水线的五条经验（全部实测踩过）：

1. **私有仓库的 macOS runner 需要付费额度**。free 账户 + 私有仓库时，macOS job 会被立即取消：日志里 started_at == completed_at、steps 列表为空、conclusion=cancelled。这不是 YAML 配置错误，看到这种「瞬间取消」先怀疑 runner 配额，而不是去改 workflow。对策：仓库转公开 / 本地构建 / 购买额度。

2. **needs 的失败会传染**。即使被依赖的 job 声明了 `continue-on-error: true`，下游 job 仍会被默认 skip。要让「部分产物失败也照常发布」，下游必须写 `if: ${{ always() }}`。这一条不写，会出现「镜像和客户端都构建成功了，Release 却没创建」。

3. 用 `softprops/action-gh-release` 在非中央 job 里上传产物时，该 job 必须声明 `permissions: contents: write`。默认的 GITHUB_TOKEN 在这些 job 上是只读的，上传会 403。

4. `actions/download-artifact` 在部分时段会持续失败（本次连续 5 次重试都下载不下来）。与其在中央 job 汇总 artifact，不如让每个构建 job 用 softprops 直接上传到 Release——少一跳，也少一个故障点。

5. 本机（国内网络）向 uploads.github.com 上传产物极易 408 超时，同样的文件在 GitHub runner 上上传很快。所以凡是需要进 GitHub Release 的产物，尽量让 CI 传，别在本地传。

适用范围：使用 GitHub Actions 做多平台发布的项目。

## 行动指南 Action Guide

- [2026-11-30 16:22] [行动指南] 下一步：等运维答复 + 并行做 M10 安全收尾（v0.1.0 已发布） — v0.1.0 已发布（回合 26）。M9 的「打包发布」部分完成，剩下的「真实环境部署」阻塞在运维。

已产出的 v0.1.0 交付物：
- DockerHub：`miaochi/mimaguanli:v0.1.0` 与 `latest`（压缩 32MB，amd64）
- GitHub Release：https://github.com/miaochi998/mimaguanli/releases/tag/v0.1.0
  - Windows `mimaguanli_0.1.0_x64_en-US.msi`（3.4MB）
  - Android `app-debug.apk`（13.7MB，debug 签名）
- macOS `mimaguanli_0.1.0_universal.dmg`（6MB）已本地构建，放在仓库 `dist/` 下；
  上传 GitHub Release 因本机到 uploads.github.com 持续 408 超时而未成功

关键约束（新发现）：**私有仓库的 macOS runner 需要付费额度**，free 账户上 job 会被立即取消
（started_at == completed_at、steps 为空）。这不是配置错误。三个选项：转公开仓库 /
本地构建 dmg / 购买额度。已建议用户选「本地构建」。

下一步（两条并行）：
1. 等运维回答《部署阶段提问单》（docs/运维对接-部署阶段.html，14 问）。优先级：
   A1 镜像拉取可达性 → B1 Caddy 反代 → B3 /srv/pm/data 权限（uid 10001）→
   C1 证书加 mima.bonnei.com → E1 Portainer 更新方式
2. M10 安全收尾（不阻塞，可先做）：TOTP 两步验证、恢复码登录页面、剪贴板 30 秒
   自动清除、全局快捷键一键遮蔽、审计查询界面

运维答复后要做的事（M9 后半段）：部署到 .10 → 三端连真实服务器完整业务验证 →
备份恢复演练 → 首次初始化建管理员。

未完成项：安卓正式签名 keystore（当前是 debug 签名，可安装可测试；keystore 一旦定下不能换）。
