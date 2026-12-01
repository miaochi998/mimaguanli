//! 路由层公共工具：编码、权限判定。
//!
//! 权限判定的规则集中在这里，避免每个 handler 各写一遍导致某处漏判。

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Serialize;

use crate::db::Db;
use crate::error::{AppError, AppResult};
use crate::routes::auth::AuthUser;

/// 校验客户端上报的 KDF 参数是否达到安全下限。
///
/// **这一条必须做**：`kdf_params` 是客户端自己上报的，服务端会原样存下并在
/// `prelogin` 时回给客户端。如果不校验，注册时传 `m=8` 就能让 Argon2id
/// 退化成几乎零成本，弱主密码立刻可爆破——而这条路径看起来完全正常。
pub fn validate_kdf_params(v: &serde_json::Value) -> AppResult<()> {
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

pub fn b64_encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn b64_decode(s: &str) -> AppResult<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(s)
        .map_err(|_| AppError::BadRequest("字段不是合法的 base64url".into()))
}

pub fn b64_decode_exact(s: &str, len: usize, name: &str) -> AppResult<Vec<u8>> {
    let v = b64_decode(s)?;
    if v.len() != len {
        return Err(AppError::BadRequest(format!("{name} 长度应为 {len} 字节")));
    }
    Ok(v)
}

/// 空间信息（返回给客户端的形态）。
#[derive(Debug, Serialize)]
pub struct SpaceResp {
    pub id: String,
    pub name_enc: String,
    pub role: String,
    pub key_version: i64,
    pub enc_space_key: String,
    pub locked: bool,
}

/// 用户在某个空间里的权限状态。
#[derive(Debug, Clone)]
pub struct SpacePerm {
    pub role: String,
    pub key_version: i64,
    pub locked: bool,
}

/// 查询用户对某空间的权限。非成员返回 `None`。
pub async fn space_perm(db: &Db, space_id: &str, user_id: &str) -> AppResult<Option<SpacePerm>> {
    let space_id = space_id.to_string();
    let user_id = user_id.to_string();

    db.call(move |c| {
        let mut stmt = c.prepare(
            "SELECT m.role, m.key_version, s.locked
             FROM space_member m JOIN space s ON s.id = m.space_id
             WHERE m.space_id = ?1 AND m.user_id = ?2
               AND m.revoked_at IS NULL AND s.deleted_seq IS NULL",
        )?;
        let mut rows = stmt.query(rusqlite::params![space_id, user_id])?;

        match rows.next()? {
            Some(r) => Ok(Some(SpacePerm {
                role: r.get(0)?,
                key_version: r.get(1)?,
                locked: r.get::<_, i64>(2)? != 0,
            })),
            None => Ok(None),
        }
    })
    .await
}

/// 要求是空间成员。
pub async fn require_member(db: &Db, space_id: &str, auth: &AuthUser) -> AppResult<SpacePerm> {
    space_perm(db, space_id, &auth.id)
        .await?
        .ok_or(AppError::Forbidden)
}

/// 要求能写（`write` 角色）。
pub fn ensure_can_write(perm: &SpacePerm) -> AppResult<()> {
    if perm.role != "write" {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// 要求空间未处于轮换锁定状态。
///
/// 轮换期间写入会用旧密钥加密新数据，commit 之后那些数据永久解不开。
pub fn ensure_not_locked(perm: &SpacePerm) -> AppResult<()> {
    if perm.locked {
        return Err(AppError::SpaceLocked);
    }
    Ok(())
}

/// 要求全局管理员。
pub fn ensure_admin(auth: &AuthUser) -> AppResult<()> {
    if auth.role != "admin" {
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// 拒绝 Web 端执行高危操作。
///
/// 关键点：**由服务端拒绝，不靠前端藏按钮**。前端隐藏只是体验，
/// 服务端拒绝才是安全边界（docs/08 §7）。
pub fn deny_web(auth: &AuthUser) -> AppResult<()> {
    if auth.device_type == "web" {
        return Err(AppError::Forbidden);
    }
    Ok(())
}
