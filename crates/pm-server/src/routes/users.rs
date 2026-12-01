//! 用户管理（仅管理员）。
//!
//! 对应「关闭自助注册」：首个管理员之后，所有账号都由管理员在此创建。

use axum::{extract::State, http::StatusCode, Json};
use serde::{Deserialize, Serialize};

use crate::db;
use crate::error::{AppError, AppResult};
use crate::routes::auth::AuthUser;
use crate::routes::common::{
    b64_decode, b64_decode_exact, b64_encode, deny_web, ensure_admin, validate_kdf_params,
};
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct CreateUserReq {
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

#[derive(Debug, Serialize)]
pub struct CreateUserResp {
    pub id: String,
    pub employee_no: String,
    pub email: String,
    pub display_name: String,
    pub role: String,
}

/// `POST /api/v1/users`（仅管理员）
pub async fn create_user(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateUserReq>,
) -> AppResult<(StatusCode, Json<CreateUserResp>)> {
    ensure_admin(&auth)?;
    deny_web(&auth)?;

    let employee_no = req.employee_no.trim().to_string();
    let email = req.email.trim().to_ascii_lowercase();
    let display_name = req.display_name.trim().to_string();

    if employee_no.is_empty() || email.is_empty() || display_name.is_empty() {
        return Err(AppError::BadRequest("工号、邮箱、姓名不能为空".into()));
    }
    if !email.contains('@') {
        return Err(AppError::BadRequest("邮箱格式不正确".into()));
    }

    validate_kdf_params(&req.kdf_params)?;

    let salt = b64_decode_exact(&req.kdf_salt, 16, "kdf_salt")?;
    let auth_key = b64_decode_exact(&req.auth_key, 32, "auth_key")?;
    let public_key = b64_decode_exact(&req.public_key, 32, "public_key")?;
    let recovery_proof = b64_decode_exact(&req.recovery_proof, 32, "recovery_proof")?;
    let enc_private_key = b64_decode(&req.enc_private_key)?;
    let enc_master_for_recovery = b64_decode(&req.enc_master_for_recovery)?;

    if enc_private_key.len() < 41 || enc_master_for_recovery.len() < 41 {
        return Err(AppError::BadRequest("私钥密文太短".into()));
    }

    // 二次哈希（与注册路径保持一致）
    let auth_key_hash = crate::routes::auth::hash_secret(&b64_encode(&auth_key))?;
    let recovery_proof_hash = crate::routes::auth::hash_secret(&b64_encode(&recovery_proof))?;

    let user_id = uuid::Uuid::new_v4().to_string();
    let now = db::now_iso();
    let kdf_params = serde_json::to_string(&req.kdf_params)
        .map_err(|_| AppError::BadRequest("kdf_params 不是合法 JSON".into()))?;

    let uid = user_id.clone();
    let resp = CreateUserResp {
        id: user_id.clone(),
        employee_no: employee_no.clone(),
        email: email.clone(),
        display_name: display_name.clone(),
        role: "member".into(),
    };

    st.db
        .call(move |c| {
            let tx = c.transaction()?;

            let dup: i64 = tx.query_row(
                "SELECT COUNT(*) FROM user WHERE email = ?1 OR employee_no = ?2",
                rusqlite::params![email, employee_no],
                |r| r.get(0),
            )?;
            if dup > 0 {
                return Err(AppError::Conflict("邮箱或工号已存在".into()));
            }

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "INSERT INTO user (
                    id, employee_no, email, display_name, role, status,
                    kdf_salt, kdf_params, auth_key_hash, recovery_proof_hash,
                    public_key, enc_private_key, enc_master_for_recovery,
                    totp_enabled, seq, created_at, updated_at
                 ) VALUES (?1,?2,?3,?4,'member','active',?5,?6,?7,?8,?9,?10,?11,0,?12,?13,?13)",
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

    tracing::info!(user_id = %uid, "管理员创建了新成员");
    Ok((StatusCode::CREATED, Json(resp)))
}

/// `GET /api/v1/users`（仅管理员）
pub async fn list_users(
    State(st): State<AppState>,
    auth: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&auth)?;

    let users = st
        .db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT id, employee_no, display_name, email, role, status, totp_enabled
                 FROM user ORDER BY created_at",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "employee_no": r.get::<_, String>(1)?,
                    "display_name": r.get::<_, String>(2)?,
                    "email": r.get::<_, String>(3)?,
                    "role": r.get::<_, String>(4)?,
                    "status": r.get::<_, String>(5)?,
                    "totp_enabled": r.get::<_, i64>(6)? != 0,
                }))
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?;

    Ok(Json(serde_json::json!({ "users": users })))
}

#[derive(Debug, Deserialize)]
pub struct UpdateUserReq {
    pub status: Option<String>,
    pub display_name: Option<String>,
}

/// `PATCH /api/v1/users/{id}`
///
/// 停用用户会立即作废其全部会话，**但不会自动轮换空间密钥**——
/// 必须继续执行轮换，否则他手里的旧密钥仍能解开已下载的密文。
pub async fn update_user(
    State(st): State<AppState>,
    auth: AuthUser,
    axum::extract::Path(user_id): axum::extract::Path<String>,
    Json(req): Json<UpdateUserReq>,
) -> AppResult<StatusCode> {
    ensure_admin(&auth)?;
    deny_web(&auth)?;

    if let Some(status) = &req.status {
        if status != "active" && status != "disabled" {
            return Err(AppError::BadRequest(
                "status 只能是 active 或 disabled".into(),
            ));
        }
    }

    let status = req.status.clone();
    let display_name = req.display_name.clone();
    let now = db::now_iso();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;

            if let Some(sv) = status {
                tx.execute(
                    "UPDATE user SET status = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![sv, now, user_id],
                )?;
                if sv == "disabled" {
                    // 立即踢下线
                    tx.execute(
                        "UPDATE session SET revoked = 1 WHERE user_id = ?1",
                        [&user_id],
                    )?;
                }
            }

            if let Some(name) = display_name {
                tx.execute(
                    "UPDATE user SET display_name = ?1, updated_at = ?2 WHERE id = ?3",
                    rusqlite::params![name, now, user_id],
                )?;
            }

            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(StatusCode::NO_CONTENT)
}
