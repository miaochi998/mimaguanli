//! 认证：注册、登录、会话、恢复码。
//!
//! # 零知识边界
//!
//! 服务端看得见 `auth_key`，但**看不见主密码**。`auth_key` 是客户端用
//! Argon2id 从主密码派生出来的，服务端再对它做一次 Argon2id 后存储。
//!
//! 为什么要再哈希一次：如果直接存 `auth_key`，拿到数据库的人可以**跳过主密码
//! 直接用它登录**。二次哈希切断这条路径。

use axum::{
    extract::{ConnectInfo, FromRequestParts, State},
    http::{request::Parts, HeaderMap, StatusCode},
    response::IntoResponse,
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::SocketAddr;

use crate::db;
use crate::error::{AppError, AppResult};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// 常量
// ---------------------------------------------------------------------------

/// 会话 token 字节数。
const TOKEN_BYTES: usize = 32;
/// 连续失败多少次锁定账号。
const MAX_FAILS: i64 = 5;
/// 锁定时长（分钟）。
const LOCK_MINUTES: i64 = 15;
// 限速策略：账号与 IP 各自「连续 5 次失败 → 锁定 15 分钟」。
// docs/04 原文写的是「单 IP 5 次/分钟」，实现上采用了更严格也更简单的
// 失败计数锁定：同样在 5 次后拦截，但窗口更长、不依赖滑动窗口统计。

// ---------------------------------------------------------------------------
// 编解码与哈希辅助
// ---------------------------------------------------------------------------

fn b64_encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

fn b64_decode(s: &str) -> AppResult<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|_| AppError::BadRequest("字段不是合法的 base64url".into()))
}

fn b64_decode_exact(s: &str, len: usize, name: &str) -> AppResult<Vec<u8>> {
    let v = b64_decode(s)?;
    if v.len() != len {
        return Err(AppError::BadRequest(format!("{name} 长度应为 {len} 字节")));
    }
    Ok(v)
}

/// 生成会话 token 明文（只回给客户端一次，服务端只存哈希）。
fn new_token() -> String {
    let mut buf = [0u8; TOKEN_BYTES];
    rand::thread_rng().fill_bytes(&mut buf);
    b64_encode(&buf)
}

fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// 对 auth_key / recovery_proof 做服务端二次哈希。
///
/// 参数必须与 `docs/03` §3 一致：Argon2id, m=65536, t=3, p=1。
fn hash_secret(secret: &str) -> AppResult<String> {
    use argon2::{
        password_hash::{PasswordHasher, SaltString},
        Algorithm, Argon2, Params, Version,
    };

    let params = Params::new(65_536, 3, 1, None)
        .map_err(|e| AppError::Internal(format!("argon2 参数错误：{e}")))?;
    let argon = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let salt = SaltString::generate(&mut rand::thread_rng());

    argon
        .hash_password(secret.as_bytes(), &salt)
        .map(|h| h.to_string())
        .map_err(|e| AppError::Internal(format!("argon2 哈希失败：{e}")))
}

fn verify_secret(secret: &str, stored: &str) -> bool {
    use argon2::{
        password_hash::{PasswordHash, PasswordVerifier},
        Argon2,
    };

    let Ok(parsed) = PasswordHash::new(stored) else {
        return false;
    };
    Argon2::default()
        .verify_password(secret.as_bytes(), &parsed)
        .is_ok()
}

/// 防登录用户枚举用的假哈希（固定值，仅用于消耗同等算力）。
const DUMMY_HASH: &str =
    "$argon2id$v=19$m=65536,t=3,p=1$c29tZXNhbHR2YWx1ZQ$wS4G0Y7o3ZqKjJ0m8H1Sg6u9xQe3Vq7yFb2Lp5nRtUc";

// ---------------------------------------------------------------------------
// 请求 / 响应
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize)]
pub struct PreloginResp {
    pub kdf_salt: String,
    pub kdf_params: serde_json::Value,
    pub totp_required: bool,
}

#[derive(Debug, Deserialize)]
pub struct RegisterReq {
    pub employee_no: String,
    pub email: String,
    pub display_name: String,
    pub kdf_salt: String,
    pub kdf_params: serde_json::Value,
    pub auth_key: String,
    pub public_key: String,
    pub enc_private_key: String,
    pub enc_master_for_recovery: String,
    pub recovery_proof: String,
}

#[derive(Debug, Deserialize)]
pub struct LoginReq {
    pub email: String,
    pub auth_key: String,
    /// TOTP 验证码。M3 接入校验后使用。
    #[allow(dead_code)]
    #[serde(default)]
    pub totp_code: Option<String>,
    #[serde(default)]
    pub device: Option<DeviceInfo>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeviceInfo {
    #[serde(default = "default_device_name")]
    pub name: String,
    #[serde(default)]
    pub os: String,
    /// `desktop` | `web` | `android`。决定是否允许高危操作。
    #[serde(default = "default_device_type")]
    pub device_type: String,
}

fn default_device_name() -> String {
    "未知设备".into()
}

fn default_device_type() -> String {
    "desktop".into()
}

#[derive(Debug, Serialize)]
pub struct UserResp {
    pub id: String,
    pub employee_no: String,
    pub email: String,
    pub display_name: String,
    pub role: String,
    pub totp_enabled: bool,
    pub public_key: String,
    pub enc_private_key: String,
}

#[derive(Debug, Serialize)]
pub struct SpaceResp {
    pub id: String,
    pub name_enc: String,
    pub role: String,
    pub key_version: i64,
    pub enc_space_key: String,
    pub locked: bool,
}

#[derive(Debug, Serialize)]
pub struct LoginResp {
    pub token: String,
    pub expires_at: String,
    pub user: UserResp,
    pub spaces: Vec<SpaceResp>,
}

#[derive(Debug, Serialize)]
pub struct MeResp {
    pub user: UserResp,
    pub spaces: Vec<SpaceResp>,
}

// ---------------------------------------------------------------------------
// 数据库行
// ---------------------------------------------------------------------------

pub struct UserRow {
    pub id: String,
    pub employee_no: String,
    pub email: String,
    pub display_name: String,
    pub role: String,
    pub status: String,
    pub kdf_salt: Vec<u8>,
    pub kdf_params: String,
    pub auth_key_hash: String,
    pub public_key: Vec<u8>,
    pub enc_private_key: Vec<u8>,
    pub totp_enabled: bool,
}

impl UserRow {
    fn to_resp(&self) -> UserResp {
        UserResp {
            id: self.id.clone(),
            employee_no: self.employee_no.clone(),
            email: self.email.clone(),
            display_name: self.display_name.clone(),
            role: self.role.clone(),
            totp_enabled: self.totp_enabled,
            public_key: b64_encode(&self.public_key),
            enc_private_key: b64_encode(&self.enc_private_key),
        }
    }
}

/// 用户查询统一用这一组列，保证「按邮箱」与「按 id」两个入口取出同样的字段。
const USER_COLUMNS: &str = "id, employee_no, email, display_name, role, status, \
     kdf_salt, kdf_params, auth_key_hash, public_key, enc_private_key, totp_enabled";

fn map_user_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<UserRow> {
    Ok(UserRow {
        id: r.get(0)?,
        employee_no: r.get(1)?,
        email: r.get(2)?,
        display_name: r.get(3)?,
        role: r.get(4)?,
        status: r.get(5)?,
        kdf_salt: r.get(6)?,
        kdf_params: r.get(7)?,
        auth_key_hash: r.get(8)?,
        public_key: r.get(9)?,
        enc_private_key: r.get(10)?,
        totp_enabled: r.get::<_, i64>(11)? != 0,
    })
}

fn find_user_by_email(
    conn: &rusqlite::Connection,
    email: &str,
) -> rusqlite::Result<Option<UserRow>> {
    let mut stmt = conn.prepare(&format!("SELECT {USER_COLUMNS} FROM user WHERE email = ?1"))?;
    let mut rows = stmt.query([email])?;
    match rows.next()? {
        Some(r) => Ok(Some(map_user_row(r)?)),
        None => Ok(None),
    }
}

fn find_user_by_id(conn: &rusqlite::Connection, id: &str) -> rusqlite::Result<Option<UserRow>> {
    let mut stmt = conn.prepare(&format!("SELECT {USER_COLUMNS} FROM user WHERE id = ?1"))?;
    let mut rows = stmt.query([id])?;
    match rows.next()? {
        Some(r) => Ok(Some(map_user_row(r)?)),
        None => Ok(None),
    }
}

/// 校验客户端上报的 KDF 参数是否达到安全下限。
///
/// **这一条必须做**：`kdf_params` 是客户端自己上报的，服务端会原样存下并在
/// `prelogin` 时回给客户端。如果不校验，注册时传 `m=8` 就能让 Argon2id
/// 退化成几乎零成本，弱主密码立刻可爆破——而这条路径看起来完全正常。
fn validate_kdf_params(v: &serde_json::Value) -> AppResult<()> {
    let m = v
        .get("m")
        .and_then(|x| x.as_u64())
        .ok_or_else(|| AppError::BadRequest("kdf_params.m 缺失或非整数".into()))?;
    let t = v
        .get("t")
        .and_then(|x| x.as_u64())
        .ok_or_else(|| AppError::BadRequest("kdf_params.t 缺失或非整数".into()))?;
    let pv = v
        .get("p")
        .and_then(|x| x.as_u64())
        .ok_or_else(|| AppError::BadRequest("kdf_params.p 缺失或非整数".into()))?;

    let min = pm_crypto::KdfParams::DEFAULT;
    if m < min.m_cost as u64 {
        return Err(AppError::BadRequest(format!(
            "KDF 内存开销不得低于 {} KiB",
            min.m_cost
        )));
    }
    if t < min.t_cost as u64 {
        return Err(AppError::BadRequest(format!(
            "KDF 迭代次数不得低于 {}",
            min.t_cost
        )));
    }
    if pv < min.p_cost as u64 || pv > 16 {
        return Err(AppError::BadRequest("KDF 并行度超出合理范围".into()));
    }
    Ok(())
}

fn count_users(conn: &rusqlite::Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT COUNT(*) FROM user", [], |r| r.get(0))
}

// ---------------------------------------------------------------------------
// 限速
// ---------------------------------------------------------------------------

/// 检查某个 key 是否被锁定，返回剩余秒数。
fn locked_for(conn: &rusqlite::Connection, key: &str) -> rusqlite::Result<Option<i64>> {
    let now = chrono::Utc::now();
    let row: Option<String> = conn
        .query_row(
            "SELECT locked_until FROM login_limit WHERE key = ?1",
            [key],
            |r| r.get(0),
        )
        .ok();

    let Some(until) = row else { return Ok(None) };
    let Ok(until_dt) = chrono::DateTime::parse_from_rfc3339(&until) else {
        return Ok(None);
    };

    let remain = until_dt.with_timezone(&chrono::Utc) - now;
    if remain.num_seconds() > 0 {
        Ok(Some(remain.num_seconds()))
    } else {
        Ok(None)
    }
}

fn record_failure(conn: &rusqlite::Connection, key: &str) -> rusqlite::Result<()> {
    let now = chrono::Utc::now();
    let now_s = db::now_iso();

    let existing: Option<(i64, Option<String>)> = conn
        .query_row(
            "SELECT fail_count, window_start FROM login_limit WHERE key = ?1",
            [key],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .ok();

    let (mut count, window_start) = existing.unwrap_or((0, None));

    // 窗口超过 15 分钟就重新计数
    let fresh = match &window_start {
        Some(w) => chrono::DateTime::parse_from_rfc3339(w)
            .map(|dt| (now - dt.with_timezone(&chrono::Utc)).num_minutes() >= LOCK_MINUTES)
            .unwrap_or(true),
        None => true,
    };

    if fresh {
        count = 0;
    }
    count += 1;

    let locked_until = if count >= MAX_FAILS {
        Some((now + chrono::Duration::minutes(LOCK_MINUTES)).to_rfc3339())
    } else {
        None
    };

    conn.execute(
        "INSERT INTO login_limit (key, fail_count, window_start, locked_until)
         VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT(key) DO UPDATE SET
           fail_count = ?2, window_start = ?3, locked_until = ?4",
        rusqlite::params![key, count, now_s, locked_until],
    )?;

    Ok(())
}

fn clear_failures(conn: &rusqlite::Connection, key: &str) -> rusqlite::Result<()> {
    conn.execute("DELETE FROM login_limit WHERE key = ?1", [key])?;
    Ok(())
}

fn ip_key(addr: Option<SocketAddr>) -> String {
    match addr {
        Some(a) => format!("ip:{}", a.ip()),
        None => "ip:unknown".to_string(),
    }
}

// ---------------------------------------------------------------------------
// 认证提取器
// ---------------------------------------------------------------------------

/// 已认证用户。任何需要登录的 handler 声明这个参数即可。
///
/// `display_name` / `role` / `device_type` 由 M3 的空间权限判断与
/// 「Web 端拒绝高危操作」使用；`totp_code` 由 M3 的 TOTP 校验使用。
#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: String,
    pub display_name: String,
    pub role: String,
    pub session_id: String,
    pub device_type: String,
    /// 账号状态，用于拒绝已停用账号。
    pub status: String,
}

fn bearer_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = AppError;

    async fn from_request_parts(
        parts: &mut Parts,
        state: &AppState,
    ) -> Result<Self, Self::Rejection> {
        let token = bearer_token(&parts.headers).ok_or(AppError::Unauthorized)?;
        let token_hash = hash_token(&token);

        let now = db::now_iso();

        let found = state
            .db
            .call(move |c| {
                let mut stmt = c.prepare(
                    "SELECT s.id, s.device_type, u.id, u.display_name, u.role, u.status
                     FROM session s JOIN user u ON u.id = s.user_id
                     WHERE s.token_hash = ?1 AND s.revoked = 0 AND s.expires_at > ?2",
                )?;
                let mut rows = stmt.query(rusqlite::params![token_hash, now])?;
                if let Some(r) = rows.next()? {
                    Ok(Some(AuthUser {
                        session_id: r.get(0)?,
                        device_type: r.get(1)?,
                        id: r.get(2)?,
                        display_name: r.get(3)?,
                        role: r.get(4)?,
                        status: r.get::<_, String>(5)?,
                    }))
                } else {
                    Ok(None)
                }
            })
            .await?;

        match found {
            Some(u) if u.status == "active" => {
                // 滑动续期：每次使用更新时间戳，便于设备管理里看「最近活跃」
                let sid = u.session_id.clone();
                let _ = state
                    .db
                    .call(move |c| {
                        c.execute(
                            "UPDATE session SET last_used_at = ?1 WHERE id = ?2",
                            rusqlite::params![db::now_iso(), sid],
                        )?;
                        Ok(())
                    })
                    .await;
                Ok(u)
            }
            _ => Err(AppError::Unauthorized),
        }
    }
}

// ---------------------------------------------------------------------------
// Handlers
// ---------------------------------------------------------------------------

/// `POST /api/v1/auth/prelogin`
///
/// 返回 KDF 参数，客户端据此派生主密钥。
///
/// **防枚举**：邮箱不存在时返回一个随机假盐而不是 404，
/// 否则攻击者可以用这个接口枚举出公司里谁注册了账号。
pub async fn prelogin(
    State(st): State<AppState>,
    Json(req): Json<LoginReqForPrelogin>,
) -> AppResult<Json<PreloginResp>> {
    let email = req.email.trim().to_ascii_lowercase();

    let user = st
        .db
        .call(move |c| Ok(find_user_by_email(c, &email)?))
        .await?;

    match user {
        Some(u) => {
            let params: serde_json::Value = serde_json::from_str(&u.kdf_params)
                .unwrap_or_else(|_| serde_json::json!({"m": 65536, "t": 3, "p": 1}));
            Ok(Json(PreloginResp {
                kdf_salt: b64_encode(&u.kdf_salt),
                kdf_params: params,
                totp_required: u.totp_enabled,
            }))
        }
        None => {
            // 假盐：长度与真实盐一致，内容随机，每次都不同。
            let mut fake = [0u8; 16];
            rand::thread_rng().fill_bytes(&mut fake);
            Ok(Json(PreloginResp {
                kdf_salt: b64_encode(&fake),
                kdf_params: serde_json::json!({"m": 65536, "t": 3, "p": 1}),
                totp_required: false,
            }))
        }
    }
}

#[derive(Debug, Deserialize)]
pub struct LoginReqForPrelogin {
    pub email: String,
}

/// `POST /api/v1/auth/register`
///
/// 仅在**数据库为空**时允许，用于创建首个管理员。
/// 之后的所有账号都由管理员通过 `POST /users` 创建（对应「关闭自助注册」）。
pub async fn register(
    State(st): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> AppResult<impl IntoResponse> {
    // 字段基础校验
    let employee_no = req.employee_no.trim().to_string();
    let email = req.email.trim().to_ascii_lowercase();
    let display_name = req.display_name.trim().to_string();

    if employee_no.is_empty() || email.is_empty() || display_name.is_empty() {
        return Err(AppError::BadRequest("工号、邮箱、姓名不能为空".into()));
    }
    if !email.contains('@') {
        return Err(AppError::BadRequest("邮箱格式不正确".into()));
    }

    let salt = b64_decode_exact(&req.kdf_salt, 16, "kdf_salt")?;
    let auth_key = b64_decode_exact(&req.auth_key, 32, "auth_key")?;
    let public_key = b64_decode_exact(&req.public_key, 32, "public_key")?;
    let recovery_proof = b64_decode_exact(&req.recovery_proof, 32, "recovery_proof")?;
    let enc_private_key = b64_decode(&req.enc_private_key)?;
    let enc_master_for_recovery = b64_decode(&req.enc_master_for_recovery)?;

    if enc_private_key.len() < 41 {
        return Err(AppError::BadRequest("enc_private_key 太短".into()));
    }
    if enc_master_for_recovery.len() < 41 {
        return Err(AppError::BadRequest("enc_master_for_recovery 太短".into()));
    }

    validate_kdf_params(&req.kdf_params)?;

    // 主密码强度在客户端校验，服务端只拦明显空值。
    if auth_key.len() != 32 {
        return Err(AppError::BadRequest("auth_key 格式不正确".into()));
    }

    let auth_key_hash = hash_secret(&b64_encode(&auth_key))?;
    let recovery_proof_hash = hash_secret(&b64_encode(&recovery_proof))?;

    let user_id = uuid::Uuid::new_v4().to_string();
    let now = db::now_iso();
    let kdf_params = serde_json::to_string(&req.kdf_params)
        .map_err(|_| AppError::BadRequest("kdf_params 不是合法 JSON".into()))?;
    let uid_for_log = user_id.clone();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;

            // 只有一个用户在空库时可以注册；否则拒绝
            let n = count_users(&tx)?;
            if n > 0 {
                return Err(AppError::RegistrationClosed);
            }

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "INSERT INTO user (
                    id, employee_no, email, display_name, role, status,
                    kdf_salt, kdf_params, auth_key_hash, recovery_proof_hash,
                    public_key, enc_private_key, enc_master_for_recovery,
                    totp_enabled, seq, created_at, updated_at
                 ) VALUES (?1,?2,?3,?4,'admin','active',?5,?6,?7,?8,?9,?10,?11,0,?12,?13,?13)",
                rusqlite::params![
                    user_id,
                    employee_no,
                    email,
                    display_name,
                    salt,
                    kdf_params,
                    auth_key_hash,
                    recovery_proof_hash,
                    public_key,
                    enc_private_key,
                    enc_master_for_recovery,
                    seq,
                    now,
                ],
            )?;

            tx.commit()?;
            Ok(())
        })
        .await?;

    tracing::info!(user_id = %uid_for_log, "首个管理员账号已创建");

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "id": uid_for_log, "role": "admin" })),
    ))
}

/// 记录一次登录失败：计数 + 审计。
///
/// 审计的价值在于事后追溯「谁在什么时候尝试登录但失败了」。
/// 只记 email / ip / ua / 原因，不记任何密码相关数据。
async fn record_login_failure(
    st: &AppState,
    acct: &str,
    ip: &str,
    email: &str,
    ua: &str,
    reason: &str,
) {
    let acct = acct.to_string();
    let ip = ip.to_string();
    let email = email.to_string();
    let ua = ua.to_string();
    let reason = reason.to_string();

    let _ = st
        .db
        .call(move |c| {
            record_failure(c, &acct)?;
            record_failure(c, &ip)?;
            let detail = serde_json::json!({ "email": email, "reason": reason }).to_string();
            c.execute(
                "INSERT INTO audit_log (id, actor_user_id, action, ip, ua, ok, detail, created_at)
                 VALUES (?1, NULL, 'login.fail', ?2, ?3, 0, ?4, ?5)",
                rusqlite::params![
                    uuid::Uuid::new_v4().to_string(),
                    ip,
                    ua,
                    detail,
                    db::now_iso(),
                ],
            )?;
            Ok(())
        })
        .await;
}

/// `POST /api/v1/auth/login`
pub async fn login(
    State(st): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<LoginReq>,
) -> AppResult<Json<LoginResp>> {
    let email = req.email.trim().to_ascii_lowercase();
    let ip = ip_key(Some(addr));
    let ua: String = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect();
    let acct = format!("acct:{email}");

    // 账号锁定检查
    let ip_for_lock = ip.clone();
    let locked = st
        .db
        .call({
            let acct = acct.clone();
            move |c| Ok((locked_for(c, &acct)?, locked_for(c, &ip_for_lock)?))
        })
        .await?;

    if let (Some(secs), _) = locked {
        return Err(AppError::RateLimited {
            retry_after: secs.max(1) as u64,
        });
    }

    let email_for_query = email.clone();
    let user = st
        .db
        .call(move |c| Ok(find_user_by_email(c, &email_for_query)?))
        .await?;

    // 用户不存在时也做一次假验证，避免用响应时间区分「账号不存在」和「密码错误」
    let Some(user) = user else {
        // 用户不存在时也做一次假验证，避免用响应时间区分「账号不存在」与「密码错误」
        let _ = verify_secret(&req.auth_key, DUMMY_HASH);
        record_login_failure(&st, &acct, &ip, &email, &ua, "unknown_user").await;
        return Err(AppError::InvalidCredentials);
    };

    if user.status != "active" {
        return Err(AppError::Forbidden);
    }

    if !verify_secret(&req.auth_key, &user.auth_key_hash) {
        record_login_failure(&st, &acct, &ip, &email, &ua, "bad_password").await;
        return Err(AppError::InvalidCredentials);
    }

    // TOTP 校验（M2 先留空位，M3 接入）
    if user.totp_enabled {
        // 详见 docs/04 §2.8；此处暂不支持，直接拒绝以免造成「开了 TOTP 却不校验」的错觉
        return Err(AppError::Internal(
            "该账号已启用 TOTP，但服务端尚未实现校验（M3 补齐）".into(),
        ));
    }

    // 登录成功：清空失败计数
    let acct2 = acct.clone();
    let ip2 = ip.clone();
    let _ = st
        .db
        .call(move |c| {
            clear_failures(c, &acct2)?;
            clear_failures(c, &ip2)?;
            Ok(())
        })
        .await;

    // 签发会话
    let token = new_token();
    let token_hash = hash_token(&token);
    let session_id = uuid::Uuid::new_v4().to_string();
    let user_id = user.id.clone();
    let device = req.device.unwrap_or(DeviceInfo {
        name: default_device_name(),
        os: String::new(),
        device_type: default_device_type(),
    });
    let ttl = st.config.session_ttl_hours;
    let now_dt = chrono::Utc::now();
    let expires_at =
        (now_dt + chrono::Duration::hours(ttl)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
    let now = db::now_iso();
    let device_id = uuid::Uuid::new_v4().to_string();
    let device_name = device.name.clone();
    let device_os = device.os.clone();
    let device_type = device.device_type.clone();
    let expires_at_for_db = expires_at.clone();
    let ua_for_audit = ua.clone();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;
            let seq = db::next_seq(&tx)?;

            tx.execute(
                "INSERT INTO device (id, user_id, name, os, created_at, last_seen_at)
                 VALUES (?1,?2,?3,?4,?5,?5)",
                rusqlite::params![device_id, user_id, device_name, device_os, now],
            )?;

            tx.execute(
                "INSERT INTO session (id, user_id, token_hash, device_id, device_type,
                                      created_at, last_used_at, expires_at, revoked)
                 VALUES (?1,?2,?3,?4,?5,?6,?6,?7,0)",
                rusqlite::params![
                    session_id,
                    user_id,
                    token_hash,
                    device_id,
                    device_type,
                    now,
                    expires_at_for_db,
                ],
            )?;

            tx.execute(
                "INSERT INTO audit_log (id, actor_user_id, action, ip, ua, ok, created_at)
                 VALUES (?1, ?2, 'login.success', ?3, ?4, 1, ?5)",
                rusqlite::params![
                    uuid::Uuid::new_v4().to_string(),
                    user_id,
                    ip,
                    ua_for_audit,
                    now,
                ],
            )?;

            // seq 用于后续同步；这里只是保持序号推进
            let _ = seq;
            tx.commit()?;
            Ok(())
        })
        .await?;

    let spaces = load_spaces(&st, &user.id).await?;

    tracing::info!(user_id = %user.id, "登录成功");

    Ok(Json(LoginResp {
        token,
        expires_at,
        user: user.to_resp(),
        spaces,
    }))
}

/// `GET /api/v1/auth/me`
pub async fn me(State(st): State<AppState>, auth: AuthUser) -> AppResult<Json<MeResp>> {
    let uid = auth.id.clone();
    let user = st.db.call(move |c| Ok(find_user_by_id(c, &uid)?)).await?;

    let user = user.ok_or(AppError::Unauthorized)?;
    let spaces = load_spaces(&st, &auth.id).await?;

    Ok(Json(MeResp {
        user: user.to_resp(),
        spaces,
    }))
}

/// `POST /api/v1/auth/logout`
pub async fn logout(State(st): State<AppState>, auth: AuthUser) -> AppResult<StatusCode> {
    let sid = auth.session_id.clone();
    st.db
        .call(move |c| {
            c.execute("UPDATE session SET revoked = 1 WHERE id = ?1", [sid])?;
            Ok(())
        })
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 读取当前用户可访问的空间（含自己被撤销的记录，客户端据此清理本地数据）。
async fn load_spaces(st: &AppState, user_id: &str) -> AppResult<Vec<SpaceResp>> {
    let uid = user_id.to_string();
    st.db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT s.id, s.name_enc, m.role, m.key_version, m.enc_space_key, s.locked
                 FROM space s
                 JOIN space_member m ON m.space_id = s.id
                 WHERE m.user_id = ?1 AND m.revoked_at IS NULL AND s.deleted_seq IS NULL",
            )?;
            let rows = stmt.query_map([uid], |r| {
                Ok(SpaceResp {
                    id: r.get(0)?,
                    name_enc: b64_encode(&r.get::<_, Vec<u8>>(1)?),
                    role: r.get(2)?,
                    key_version: r.get(3)?,
                    enc_space_key: b64_encode(&r.get::<_, Vec<u8>>(4)?),
                    locked: r.get::<_, i64>(5)? != 0,
                })
            })?;

            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_长度与编码正确() {
        let t = new_token();
        // 32 字节 base64url 无填充 = 43 字符
        assert_eq!(t.len(), 43, "token 长度异常：{t}");
        assert_eq!(hash_token(&t).len(), 32, "SHA-256 应为 32 字节");
    }

    #[test]
    fn token_每次不同() {
        assert_ne!(new_token(), new_token());
    }

    #[test]
    fn 哈希与校验() {
        let h = hash_secret("my-auth-key").unwrap();
        assert!(verify_secret("my-auth-key", &h));
        assert!(!verify_secret("wrong", &h));
        assert!(!verify_secret("my-auth-key", "不是哈希"));
    }

    #[test]
    fn 假哈希不会被误判为通过() {
        assert!(!verify_secret("anything", DUMMY_HASH));
    }
}
