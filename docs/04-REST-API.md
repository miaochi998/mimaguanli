# 04 · REST API 草案

> 状态：已定稿（2026-11-30）
> Base URL：`https://app.bonnei.com/api/v1`
> 认证：`Authorization: Bearer <token>`
> 传输：仅 HTTPS（WireGuard 内）。**不做证书 pinning、不做 mTLS。**

---

## 0. 通用约定

### 0.1 请求与响应

- Content-Type：`application/json; charset=utf-8`
- 二进制字段一律 base64url 编码的字符串
- 时间一律 ISO 8601 UTC，如 `2026-11-30T11:22:33Z`
- 所有响应 `Cache-Control: no-store`

### 0.2 硬性限额（来自运维约定，必须遵守）

| 项 | 值 | 对 API 的影响 |
|---|---|---|
| 请求体上限 | **10 MiB** | 批量接口必须分页，单批 ≤ 100 条 |
| 单请求超时 | **60 s** | 同步分页；长操作拆成多个请求 |
| 容器重启 | 2~5 s 502 | 客户端退避重试 |
| 维护 | 503 + `Retry-After: 60` | 客户端等待后重试 |
| 反代限速 | 无 | 限速由应用层自己做 |
| UA 过滤/WAF | 无 | Tauri UA 不会被拦，无需伪装 |

### 0.3 错误格式

```json
{ "error": { "code": "rate_limited", "message": "尝试过于频繁，请 45 秒后重试", "retry_after": 45 } }
```

| HTTP | code | 含义 |
|---|---|---|
| 400 | `bad_request` | 参数缺失或格式错 |
| 401 | `unauthorized` | 未登录 / token 过期 / 已撤销 |
| 403 | `forbidden` | 已登录但无权限（不在该空间） |
| 404 | `not_found` | 资源不存在或已删 |
| 409 | `conflict` | 乐观锁冲突（`base_seq` 不匹配） |
| 409 | `already_member` / `last_admin` | 业务冲突 |
| 413 | `payload_too_large` | 超过 10 MiB 或单卡超 64 KiB |
| 423 | `space_locked` | 空间正在轮换密钥，禁止写入 |
| 429 | `rate_limited` | 触发限速（带 `retry_after`） |
| 500 | `internal` | 服务端异常 |
| 503 | `unavailable` | 维护中（带 `Retry-After`） |

### 0.4 客户端重试策略（与运维约定对齐）

- 502 / 503：**5 秒退避，重试 3 次**
- 429：按 `retry_after` 等待，不计入 3 次
- 401：清 token，回登录页，不重试
- 409：不重试，走冲突流程

### 0.5 幂等性

- **卡片 ID 由客户端生成**（UUID v4）。创建接口为 upsert 语义：同 ID 重复提交不会产生重复卡片，只更新。
- 创建/更新都带 `client_op_id`（客户端生成的 UUID），服务端最近 10 分钟内去重，防止网络超时重试造成双写。

---

## 1. 健康检查

### `GET /healthz`
无需认证。供 Docker / 运维探活。

```json
{ "status": "ok", "version": "0.1.0", "db": "ok" }
```
必须**不访问任何加密数据**，2 秒内返回。

---

## 2. 认证

### 2.1 `POST /auth/prelogin`

拿 KDF 参数，客户端才能派生主密钥。

**Req**
```json
{ "email": "zhang@bonnei.com" }
```
**Resp 200**
```json
{ "kdf_salt": "b64url", "kdf_params": {"m":65536,"t":3,"p":1}, "totp_required": true }
```
**错误**：`404 not_found`（未注册）；`429 rate_limited`

> ⚠️ 防枚举：未注册时仍返回一个**随机假 salt**（200），让攻击者无法区分。登录阶段用统一的 `401 invalid_credentials`。

### 2.2 `POST /auth/login`

**Req**
```json
{
  "email": "zhang@bonnei.com",
  "auth_key": "b64url",          // 32B
  "totp_code": "123456",         // 若 totp_required
  "device": { "name": "MacBook Pro", "os": "macos" }
}
```
**Resp 200**
```json
{
  "token": "b64url",             // 32B 随机
  "expires_at": "2026-11-30T23:22:33Z",
  "user": {
    "id": "uuid", "employee_no": "001", "email": "…",
    "display_name": "张三", "role": "admin", "totp_enabled": true,
    "public_key": "b64url",
    "enc_private_key": "b64url"
  },
  "spaces": [
    { "id": "uuid", "name_enc": "b64url", "role": "write", "key_version": 2,
      "enc_space_key": "b64url", "locked": false }
  ]
}
```
**错误**：`401 invalid_credentials` / `401 totp_invalid` / `423 account_locked` / `429 rate_limited`

### 2.3 `POST /auth/register`

仅两种场景允许：
1. 系统里**没有任何用户**（首个管理员引导）
2. 管理员已登录，为本公司创建成员（走 §6.2）

首个管理员的字段见 03 §4。

### 2.4 `POST /auth/logout`
作废当前 token。幂等。

### 2.5 `GET /auth/me`
返回当前用户 + 空间列表（同 login 的 `user`/`spaces` 部分）。用于 token 恢复后的重新初始化。

### 2.6 `POST /auth/recover`

用恢复码救回数据（见 03 §7）。

**Req**
```json
{ "email": "…", "recovery_proof": "b64url", "totp_code": "…" }
```
**Resp 200**
```json
{ "token": "b64url", "enc_master_for_recovery": "b64url" }
```

### 2.7 `POST /auth/change-password`

主密码变更（自动重加密 `enc_private_key` 与 `enc_master_for_recovery`）。

**Req**
```json
{
  "old_auth_key": "b64url",
  "new_auth_key": "b64url",
  "new_kdf_salt": "b64url",
  "new_enc_private_key": "b64url",
  "new_enc_master_for_recovery": "b64url"
}
```
**说明**：空间密钥与卡片密文**完全不变**，因为 `space_key` 由 `sk` 解封装，而 `sk` 只换了加密外壳。

### 2.8 TOTP

| 接口 | 说明 |
|---|---|
| `POST /auth/totp/setup` | 返回 secret（base32）+ otpauth URL，此时未启用 |
| `POST /auth/totp/enable` | 提交首次验证码，启用 |
| `POST /auth/totp/disable` | 需主密码 auth_key 确认 |

---

## 3. 空间

### 3.1 `GET /spaces`
返回 `login` 里的 `spaces` 数组（含当前用户自己的 `enc_space_key`）。

### 3.2 `POST /spaces`

创建一个空间。创建者自动成为 `write` 成员并持有密钥。

**Req**
```json
{
  "id": "uuid",                  // 客户端生成
  "name_enc": "b64url",          // Seal(space_key, aad="pm/space/v1"||id)
  "key_version": 1,
  "enc_space_key": "b64url"      // 用创建者自己的公钥封装
}
```
**Resp 201**：`{ "space": {...}, "seq": 1205 }`

### 3.3 `PATCH /spaces/:id`
```json
{ "name_enc": "b64url", "base_seq": 1203 }
```

### 3.4 `DELETE /spaces/:id`
软删除。仅管理员或空间创建者可调。

### 3.5 `GET /spaces/:id/members`
```json
{
  "members": [
    { "user_id": "uuid", "display_name": "张三", "employee_no": "001",
      "role": "write", "key_version": 2, "granted_at": "…", "revoked_at": null }
  ]
}
```

### 3.6 `POST /spaces/:id/members` 授权

**Req**
```json
{
  "user_id": "uuid",
  "role": "read" | "write",
  "enc_space_key": "b64url",     // 用目标成员公钥封装，见 03 §6.1
  "key_version": 2
}
```
**错误**：`403 forbidden`（非管理员）/ `423 space_locked`

### 3.7 `PATCH /spaces/:id/members/:user_id`
改角色：`{ "role": "read" | "write" }`。

### 3.8 `DELETE /spaces/:id/members/:user_id` 撤权

- 只写 `revoked_at` + 新 `seq`，不删行（客户端要靠这个感知被踢）
- 返回提示：**必须继续执行轮换，否则对方手里的密钥仍能解旧数据**

### 3.9 空间密钥轮换

四步事务，在 03 §8.1 已定义。**整个期间空间 `locked = true`。**

```
POST /spaces/:id/rotate/begin
  Req:  { "new_key_version": 3 }
  Resp: { "rotate_id": "uuid" }

POST /spaces/:id/rotate/:rid/items
  Req:  { "items": [ { "id":"uuid", "blob_enc":"b64url" } ] }   // 每批 ≤ 100
  Resp: { "accepted": 100, "remaining": 3400 }

POST /spaces/:id/rotate/:rid/members
  Req:  { "members": [ { "user_id":"uuid", "enc_space_key":"b64url" } ] }

POST /spaces/:id/rotate/:rid/commit
  Resp: { "key_version": 3, "items_rotated": 3500, "history_purged": 88 }

POST /spaces/:id/rotate/:rid/abort
  回滚：空间恢复为旧密钥、解锁
```

**约束**：
- commit 前空间不可写（`423 space_locked`）
- 超过 1 小时未完成自动 abort
- `begin` 时立即清除该空间全部 `item_history`（03 §8.3）

---

## 4. 卡片

### 4.1 `POST /items` 创建

**Req**
```json
{
  "id": "uuid",                  // 客户端生成，幂等键
  "space_id": "uuid",
  "blob_enc": "b64url",          // Seal(space_key, aad="pm/item/v1"||space_id||id||key_version)
  "key_version": 2,
  "client_op_id": "uuid"
}
```
**Resp 201**：`{ "id": "uuid", "seq": 1206, "updated_at": "…" }`

**校验**：`blob_enc` ≤ 64 KiB；空间成员且 role ≥ write；空间未锁定。

### 4.2 `PUT /items/:id` 更新

**Req**
```json
{
  "blob_enc": "b64url",
  "key_version": 2,
  "base_seq": 1206,              // 乐观锁
  "client_op_id": "uuid"
}
```
**Resp 200**：`{ "seq": 1207, "updated_at": "…" }`
**错误**：`409 conflict`（`base_seq` 落后，响应里带服务端当前 blob 供用户对比）

### 4.3 `DELETE /items/:id`

软删除 + 分配新 `seq`。历史版本一并删除（避免「删了但历史里还在」的隐私问题）。

### 4.4 `GET /items/:id/history`

```json
{ "versions": [ { "id":"uuid", "blob_enc":"b64url", "key_version":2, "changed_by":"张三", "created_at":"…" } ] }
```

---

## 5. 同步

### 5.1 `GET /sync/changes?since=<seq>&limit=200`

见 02 §2.1。这是**客户端唯一数据来源**，语义是「增量」。

**返回字段**：`items[]`、`tombstones[]`、`spaces[]`、`members[]`、`next_seq`、`has_more`

**服务端查询逻辑（示意）：**
```sql
-- items
SELECT id, space_id, blob_enc, key_version, seq
FROM item
WHERE seq > :since AND deleted_seq IS NULL
  AND space_id IN (用户可访问的空间)
ORDER BY seq LIMIT :limit;

-- tombstones
SELECT id, space_id, deleted_seq FROM item
WHERE deleted_seq > :since AND space_id IN (...)

-- spaces
SELECT ... FROM space WHERE seq > :since AND id IN (...)

-- members（含自己被撤销的记录）
SELECT ... FROM space_member
WHERE seq > :since AND (space_id IN (...) OR user_id = :me)
```

`limit` 是**每类实体各自的上限**，不是总数。这样单页体积可控。

### 5.2 `GET /sync/stream` （SSE）

```
event: hello
data: {"since": 1206}

event: change
data: {"seq": 1234}

: heartbeat（每 30 秒）
```

- 携带 Bearer token
- 断线重连由客户端做（5s/15s/45s）
- **推送只用于加速，正确性全部依赖 `pull`**

### 5.3 `GET /sync/state`

轻量检查：`{ "server_seq": 1240 }`，用于客户端判断是否需要 pull。可选优化。

---

## 6. 用户管理（管理员）

### 6.1 `GET /users`
```json
{ "users": [ { "id":"uuid", "employee_no":"001", "display_name":"张三", "role":"member", "status":"active", "totp_enabled":true } ] }
```
不返回公钥散列以外的敏感字段。

### 6.2 `POST /users` 创建成员

**由管理员创建，不走自助注册**（对应交接文档「关闭自助注册」）。

**Req**
```json
{
  "employee_no": "002", "email": "li@bonnei.com", "display_name": "李四",
  "kdf_salt": "b64url", "kdf_params": {"m":65536,"t":3,"p":1},
  "auth_key": "b64url", "public_key": "b64url",
  "enc_private_key": "b64url",
  "enc_master_for_recovery": "b64url",
  "recovery_proof": "b64url"
}
```

> 注意：这里由一个「成员码」承载。管理员在自己的客户端输入新人提供的**成员码**（内含 `public_key` + 一次性初始凭证），客户端生成上述全部字段后提交。新人首次登录后**必须立刻改主密码**。

### 6.3 `PATCH /users/:id`
`{ "status": "active" | "disabled" }` 或 `{ "display_name": "…" }`

禁用用户时：立即作废其所有 session，**但不会自动轮换空间密钥**——UI 必须提示管理员继续执行轮换。

### 6.4 `POST /users/:id/reset`
生成新的一次性初始凭证，用于成员忘记主密码但不想用恢复码时（管理员重置 = 该成员数据仍可解，因为私钥没变，只是重新设置主密码壳）。需审计。

---

## 7. 审计

### 7.1 `GET /audit?from=&to=&actor=&space_id=&item_id=&limit=100&cursor=`
仅管理员。只读。

```json
{
  "entries": [
    { "id":"uuid", "actor":"张三", "action":"view.secret",
      "space_id":"uuid", "space_name":"财务", "item_id":"uuid",
      "ip":"10.10.10.10", "ok":true, "created_at":"…" }
  ],
  "next_cursor": "…"
}
```

### 7.2 `POST /audit/report`
客户端上报敏感操作（零知识下服务端无法自己发现）。

```json
{ "action": "view.secret" | "copy.secret", "space_id": "uuid", "item_id": "uuid" }
```
限速：每客户端 60 次/分钟（避免刷库）。

---

## 8. 接口清单速查

| 方法 | 路径 | 用途 |
|---|---|---|
| GET | `/healthz` | 探活 |
| POST | `/auth/prelogin` | 取 KDF 参数 |
| POST | `/auth/login` | 登录 |
| POST | `/auth/register` | 注册（仅首管理员/管理员建成员） |
| POST | `/auth/logout` | 登出 |
| GET | `/auth/me` | 当前身份 + 空间 |
| POST | `/auth/recover` | 恢复码救数据 |
| POST | `/auth/change-password` | 改主密码 |
| POST | `/auth/totp/setup` | TOTP 初始化 |
| POST | `/auth/totp/enable` | 启用 TOTP |
| POST | `/auth/totp/disable` | 关闭 TOTP |
| GET | `/spaces` | 空间列表 |
| POST | `/spaces` | 创建空间 |
| PATCH | `/spaces/:id` | 改名 |
| DELETE | `/spaces/:id` | 删除 |
| GET | `/spaces/:id/members` | 成员列表 |
| POST | `/spaces/:id/members` | 授权 |
| PATCH | `/spaces/:id/members/:uid` | 改角色 |
| DELETE | `/spaces/:id/members/:uid` | 撤权 |
| POST | `/spaces/:id/rotate/begin` | 轮换开始 |
| POST | `/spaces/:id/rotate/:rid/items` | 轮换·卡片分片 |
| POST | `/spaces/:id/rotate/:rid/members` | 轮换·密钥重分发 |
| POST | `/spaces/:id/rotate/:rid/commit` | 轮换提交 |
| POST | `/spaces/:id/rotate/:rid/abort` | 轮换中止 |
| POST | `/items` | 创建卡片 |
| PUT | `/items/:id` | 更新卡片 |
| DELETE | `/items/:id` | 删除卡片 |
| GET | `/items/:id/history` | 历史版本 |
| GET | `/sync/changes` | 增量拉取 |
| GET | `/sync/stream` | SSE 推送 |
| GET | `/sync/state` | 版本探测 |
| GET | `/users` | 成员列表 |
| POST | `/users` | 创建成员 |
| PATCH | `/users/:id` | 启停/改名 |
| POST | `/users/:id/reset` | 重置初始凭证 |
| GET | `/audit` | 审计查询 |
| POST | `/audit/report` | 客户端上报 |

共 **40 个端点**。第一版（P0）需要其中约 **28 个**：去掉 TOTP 三个、审计查询、成员重置可放 P1。
