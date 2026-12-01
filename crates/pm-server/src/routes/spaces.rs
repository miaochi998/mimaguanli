//! 空间与成员管理，以及空间密钥轮换。
//!
//! 权限模型（docs/01 §3）：空间级 `read` / `write`，全局 `admin`。
//! 9 人公司只有 1 个管理员，所有成员管理都收敛到他一个人。

use axum::{
    extract::{Path, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;

use crate::db::{self, Db};
use crate::error::{AppError, AppResult};
use crate::routes::auth::AuthUser;
use crate::routes::common::{
    b64_decode, b64_encode, deny_web, ensure_admin, ensure_can_write, ensure_not_locked,
    require_member, SpaceResp,
};
use crate::state::AppState;

// ---------------------------------------------------------------------------
// 读取该用户可访问的全部空间
// ---------------------------------------------------------------------------

/// 列出用户的空间。login / me / list 三处共用。
pub async fn load_spaces(db: &Db, user_id: &str) -> AppResult<Vec<SpaceResp>> {
    let uid = user_id.to_string();
    db.call(move |c| {
        let mut stmt = c.prepare(
            "SELECT s.id, s.name_enc, m.role, m.key_version, m.enc_space_key, s.locked
             FROM space s
             JOIN space_member m ON m.space_id = s.id
             WHERE m.user_id = ?1 AND m.revoked_at IS NULL AND s.deleted_seq IS NULL
             ORDER BY s.created_at",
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

/// `GET /api/v1/spaces`
pub async fn list_spaces(
    State(st): State<AppState>,
    auth: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    let spaces = load_spaces(&st.db, &auth.id).await?;
    Ok(Json(serde_json::json!({ "spaces": spaces })))
}

// ---------------------------------------------------------------------------
// 创建 / 改名 / 删除
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct CreateSpaceReq {
    pub id: String,
    pub name_enc: String,
    pub key_version: i64,
    pub enc_space_key: String,
}

/// `POST /api/v1/spaces`
///
/// **Web 端允许创建空间。**
///
/// 最初的设计把空间创建归为「高危操作」，但那样会让只用浏览器的用户彻底
/// 无法起步——没有空间就建不了卡片。实际风险对比：创建空间只是为自己生成
/// 一把新密钥，不涉及任何他人的权限；真正的高危是成员管理与密钥轮换。
pub async fn create_space(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateSpaceReq>,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    ensure_admin(&auth)?;

    // 空间 id 由客户端生成，必须是合法 UUID（同时避免奇怪字符串入库）
    uuid::Uuid::parse_str(&req.id)
        .map_err(|_| AppError::BadRequest("空间 id 必须是 UUID".into()))?;

    let name_enc = b64_decode(&req.name_enc)?;
    let enc_space_key = b64_decode(&req.enc_space_key)?;

    if name_enc.is_empty() || name_enc.len() > 4096 {
        return Err(AppError::BadRequest("空间名密文长度异常".into()));
    }
    if req.key_version < 1 {
        return Err(AppError::BadRequest("key_version 必须 >= 1".into()));
    }

    let space_id = req.id.clone();
    let user_id = auth.id.clone();
    let now = db::now_iso();
    let key_version = req.key_version;

    let seq = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;
            let seq = db::next_seq(&tx)?;

            tx.execute(
                "INSERT INTO space (id, name_enc, key_version, locked, created_by, created_at, updated_at, seq)
                 VALUES (?1, ?2, ?3, 0, ?4, ?5, ?5, ?6)",
                rusqlite::params![space_id, name_enc, key_version, user_id, now, seq],
            )?;

            // 创建者自动成为 write 成员并持有密钥封装
            tx.execute(
                "INSERT INTO space_member (space_id, user_id, role, enc_space_key, key_version,
                                           granted_by, granted_at, seq)
                 VALUES (?1, ?2, 'write', ?3, ?4, ?2, ?5, ?6)",
                rusqlite::params![space_id, user_id, enc_space_key, key_version, now, seq],
            )?;

            tx.commit()?;
            Ok(seq)
        })
        .await?;

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({ "id": req.id, "seq": seq })),
    ))
}

#[derive(Debug, Deserialize)]
pub struct UpdateSpaceReq {
    pub name_enc: String,
    #[serde(default)]
    pub base_seq: Option<i64>,
}

/// `PATCH /api/v1/spaces/{id}`
pub async fn update_space(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(space_id): Path<String>,
    Json(req): Json<UpdateSpaceReq>,
) -> AppResult<Json<serde_json::Value>> {
    deny_web(&auth)?;
    let perm = require_member(&st.db, &space_id, &auth).await?;
    ensure_can_write(&perm)?;
    ensure_not_locked(&perm)?;

    let name_enc = b64_decode(&req.name_enc)?;
    if name_enc.is_empty() || name_enc.len() > 4096 {
        return Err(AppError::BadRequest("空间名密文长度异常".into()));
    }

    let now = db::now_iso();
    let base_seq = req.base_seq;

    let seq = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;

            if let Some(expected) = base_seq {
                let cur: i64 =
                    tx.query_row("SELECT seq FROM space WHERE id = ?1", [&space_id], |r| {
                        r.get(0)
                    })?;
                if cur != expected {
                    return Err(AppError::Conflict("空间已被其他人修改".into()));
                }
            }

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "UPDATE space SET name_enc = ?1, updated_at = ?2, seq = ?3 WHERE id = ?4",
                rusqlite::params![name_enc, now, seq, space_id],
            )?;
            tx.commit()?;
            Ok(seq)
        })
        .await?;

    Ok(Json(serde_json::json!({ "seq": seq })))
}

/// `DELETE /api/v1/spaces/{id}`
///
/// 软删除：写 `deleted_seq`，客户端同步时据此移除。
pub async fn delete_space(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(space_id): Path<String>,
) -> AppResult<StatusCode> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    st.db
        .call(move |c| {
            let tx = c.transaction()?;
            let seq = db::next_seq(&tx)?;
            tx.execute(
                "UPDATE space SET deleted_seq = ?1, seq = ?1 WHERE id = ?2 AND deleted_seq IS NULL",
                rusqlite::params![seq, space_id],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(StatusCode::NO_CONTENT)
}

// ---------------------------------------------------------------------------
// 成员
// ---------------------------------------------------------------------------

/// `GET /api/v1/spaces/{id}/members`
pub async fn list_members(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(space_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    require_member(&st.db, &space_id, &auth).await?;

    let members = st
        .db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT u.id, u.employee_no, u.display_name, m.role, m.key_version,
                        m.granted_at, m.revoked_at
                 FROM space_member m JOIN user u ON u.id = m.user_id
                 WHERE m.space_id = ?1
                 ORDER BY m.granted_at",
            )?;
            let rows = stmt.query_map([space_id], |r| {
                Ok(serde_json::json!({
                    "user_id": r.get::<_, String>(0)?,
                    "employee_no": r.get::<_, String>(1)?,
                    "display_name": r.get::<_, String>(2)?,
                    "role": r.get::<_, String>(3)?,
                    "key_version": r.get::<_, i64>(4)?,
                    "granted_at": r.get::<_, String>(5)?,
                    "revoked_at": r.get::<_, Option<String>>(6)?,
                }))
            })?;
            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?;

    Ok(Json(serde_json::json!({ "members": members })))
}

#[derive(Debug, Deserialize)]
pub struct AddMemberReq {
    pub user_id: String,
    pub role: String,
    pub enc_space_key: String,
    pub key_version: i64,
}

/// `POST /api/v1/spaces/{id}/members`
pub async fn add_member(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(space_id): Path<String>,
    Json(req): Json<AddMemberReq>,
) -> AppResult<StatusCode> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    let perm = require_member(&st.db, &space_id, &auth).await?;
    ensure_not_locked(&perm)?;

    if req.role != "read" && req.role != "write" {
        return Err(AppError::BadRequest("role 只能是 read 或 write".into()));
    }
    let enc_space_key = b64_decode(&req.enc_space_key)?;
    if enc_space_key.len() < 41 {
        return Err(AppError::BadRequest("enc_space_key 太短".into()));
    }

    let now = db::now_iso();
    let target = req.user_id.clone();
    let role = req.role.clone();
    let key_version = req.key_version;
    let granted_by = auth.id.clone();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;

            // 目标用户必须存在且启用
            let exists: i64 = tx.query_row(
                "SELECT COUNT(*) FROM user WHERE id = ?1 AND status = 'active'",
                [&target],
                |r| r.get(0),
            )?;
            if exists == 0 {
                return Err(AppError::NotFound);
            }

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "INSERT INTO space_member (space_id, user_id, role, enc_space_key, key_version,
                                           granted_by, granted_at, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(space_id, user_id) DO UPDATE SET
                   role = ?3, enc_space_key = ?4, key_version = ?5,
                   revoked_at = NULL, seq = ?8",
                rusqlite::params![
                    space_id,
                    target,
                    role,
                    enc_space_key,
                    key_version,
                    granted_by,
                    now,
                    seq
                ],
            )?;

            tx.execute(
                "INSERT INTO audit_log (id, actor_user_id, action, space_id, ok, created_at)
                 VALUES (?1, ?2, 'member.grant', ?3, 1, ?4)",
                rusqlite::params![uuid::Uuid::new_v4().to_string(), granted_by, space_id, now],
            )?;

            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(StatusCode::NO_CONTENT)
}

#[derive(Debug, Deserialize)]
pub struct UpdateMemberReq {
    pub role: String,
}

/// `PATCH /api/v1/spaces/{id}/members/{uid}`
pub async fn update_member(
    State(st): State<AppState>,
    auth: AuthUser,
    Path((space_id, user_id)): Path<(String, String)>,
    Json(req): Json<UpdateMemberReq>,
) -> AppResult<StatusCode> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    if req.role != "read" && req.role != "write" {
        return Err(AppError::BadRequest("role 只能是 read 或 write".into()));
    }

    let role = req.role.clone();
    let now = db::now_iso();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;
            let seq = db::next_seq(&tx)?;
            let n = tx.execute(
                "UPDATE space_member SET role = ?1, seq = ?2
                 WHERE space_id = ?3 AND user_id = ?4 AND revoked_at IS NULL",
                rusqlite::params![role, seq, space_id, user_id],
            )?;
            if n == 0 {
                return Err(AppError::NotFound);
            }
            tx.commit()?;
            Ok(())
        })
        .await?;

    let _ = now;
    Ok(StatusCode::NO_CONTENT)
}

/// `DELETE /api/v1/spaces/{id}/members/{uid}`
///
/// 撤权只写 `revoked_at` + 新 seq，**不删行**——客户端靠这条记录
/// 感知「我被踢了」，从而立刻清掉本地明文。
///
/// 注意：撤权本身不能消除他已持有的旧密钥，必须继续执行密钥轮换。
pub async fn remove_member(
    State(st): State<AppState>,
    auth: AuthUser,
    Path((space_id, user_id)): Path<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    let now = db::now_iso();
    let actor = auth.id.clone();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;
            let seq = db::next_seq(&tx)?;
            let n = tx.execute(
                "UPDATE space_member SET revoked_at = ?1, seq = ?2
                 WHERE space_id = ?3 AND user_id = ?4 AND revoked_at IS NULL",
                rusqlite::params![now, seq, space_id, user_id],
            )?;
            if n == 0 {
                return Err(AppError::NotFound);
            }

            tx.execute(
                "INSERT INTO audit_log (id, actor_user_id, action, space_id, ok, created_at)
                 VALUES (?1, ?2, 'member.revoke', ?3, 1, ?4)",
                rusqlite::params![uuid::Uuid::new_v4().to_string(), actor, space_id, now],
            )?;

            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(Json(serde_json::json!({
        "revoked": true,
        "warning": "撤权不消除对方已持有的旧密钥，必须继续执行空间密钥轮换"
    })))
}

// ---------------------------------------------------------------------------
// 空间密钥轮换
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
pub struct RotateBeginReq {
    pub new_key_version: i64,
}

/// `POST /api/v1/spaces/{id}/rotate/begin`
///
/// 进入锁定状态并清除该空间全部历史版本。
///
/// **为什么必须清除历史**：历史版本用旧空间密钥加密，离职者手里有旧密钥，
/// 不清除的话他能解开历史里的旧密码，轮换等于没做。
pub async fn rotate_begin(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(space_id): Path<String>,
    Json(req): Json<RotateBeginReq>,
) -> AppResult<Json<serde_json::Value>> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    let perm = require_member(&st.db, &space_id, &auth).await?;
    if perm.locked {
        return Err(AppError::SpaceLocked);
    }
    if req.new_key_version <= perm.key_version {
        return Err(AppError::BadRequest(
            "new_key_version 必须大于当前版本".into(),
        ));
    }

    let rotate_id = uuid::Uuid::new_v4().to_string();
    let new_key_version = req.new_key_version;
    let now = db::now_iso();
    let rid = rotate_id.clone();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;

            tx.execute(
                "UPDATE space SET locked = 1, updated_at = ?1 WHERE id = ?2",
                rusqlite::params![now, space_id],
            )?;

            // 历史版本必须清除（见函数文档）
            tx.execute("DELETE FROM item_history WHERE space_id = ?1", [&space_id])?;

            tx.execute(
                "INSERT INTO rotation (id, space_id, new_key_version, status, created_at, updated_at)
                 VALUES (?1, ?2, ?3, 'in_progress', ?4, ?4)",
                rusqlite::params![rotate_id, space_id, new_key_version, now],
            )?;

            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(Json(serde_json::json!({ "rotate_id": rid })))
}

#[derive(Debug, Deserialize)]
pub struct RotateItem {
    pub id: String,
    pub blob_enc: String,
}

#[derive(Debug, Deserialize)]
pub struct RotateItemsReq {
    pub items: Vec<RotateItem>,
}

/// `POST /api/v1/spaces/{id}/rotate/{rid}/items`
///
/// 分批提交重新加密后的卡片。每批上限 100 条（受 10 MiB 请求体限制）。
pub async fn rotate_items(
    State(st): State<AppState>,
    auth: AuthUser,
    Path((space_id, rotate_id)): Path<(String, String)>,
    Json(req): Json<RotateItemsReq>,
) -> AppResult<Json<serde_json::Value>> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    if req.items.is_empty() {
        return Err(AppError::BadRequest("items 不能为空".into()));
    }
    if req.items.len() > 100 {
        return Err(AppError::BadRequest("每批最多 100 条".into()));
    }

    let mut pairs = Vec::with_capacity(req.items.len());
    for it in &req.items {
        uuid::Uuid::parse_str(&it.id)
            .map_err(|_| AppError::BadRequest("item id 必须是 UUID".into()))?;
        let blob = b64_decode(&it.blob_enc)?;
        if blob.is_empty() || blob.len() > 65_536 {
            return Err(AppError::PayloadTooLarge);
        }
        pairs.push((it.id.clone(), blob));
    }

    let now = db::now_iso();

    let done = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;

            let (status, new_kv): (String, i64) = tx.query_row(
                "SELECT status, new_key_version FROM rotation WHERE id = ?1 AND space_id = ?2",
                rusqlite::params![rotate_id, space_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if status != "in_progress" {
                return Err(AppError::BadRequest("轮换会话已结束".into()));
            }

            let mut n = 0usize;
            for (id, blob) in pairs {
                let seq = db::next_seq(&tx)?;
                let affected = tx.execute(
                    "UPDATE item SET blob_enc = ?1, key_version = ?2, seq = ?3, updated_at = ?4
                     WHERE id = ?5 AND space_id = ?6 AND deleted_seq IS NULL",
                    rusqlite::params![blob, new_kv, seq, now, id, space_id],
                )?;
                n += affected;
            }

            tx.commit()?;
            Ok(n)
        })
        .await?;

    Ok(Json(serde_json::json!({ "updated": done })))
}

#[derive(Debug, Deserialize)]
pub struct RotateMember {
    pub user_id: String,
    pub enc_space_key: String,
}

#[derive(Debug, Deserialize)]
pub struct RotateMembersReq {
    pub members: Vec<RotateMember>,
}

/// `POST /api/v1/spaces/{id}/rotate/{rid}/members`
pub async fn rotate_members(
    State(st): State<AppState>,
    auth: AuthUser,
    Path((space_id, rotate_id)): Path<(String, String)>,
    Json(req): Json<RotateMembersReq>,
) -> AppResult<Json<serde_json::Value>> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    if req.members.is_empty() {
        return Err(AppError::BadRequest("members 不能为空".into()));
    }

    let mut pairs = Vec::with_capacity(req.members.len());
    for m in &req.members {
        let k = b64_decode(&m.enc_space_key)?;
        if k.len() < 41 {
            return Err(AppError::BadRequest("enc_space_key 太短".into()));
        }
        pairs.push((m.user_id.clone(), k));
    }

    let done = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;

            let (status, new_kv): (String, i64) = tx.query_row(
                "SELECT status, new_key_version FROM rotation WHERE id = ?1 AND space_id = ?2",
                rusqlite::params![rotate_id, space_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if status != "in_progress" {
                return Err(AppError::BadRequest("轮换会话已结束".into()));
            }

            let mut n = 0usize;
            for (uid, key) in pairs {
                let seq = db::next_seq(&tx)?;
                n += tx.execute(
                    "UPDATE space_member SET enc_space_key = ?1, key_version = ?2, seq = ?3
                     WHERE space_id = ?4 AND user_id = ?5 AND revoked_at IS NULL",
                    rusqlite::params![key, new_kv, seq, space_id, uid],
                )?;
            }

            tx.commit()?;
            Ok(n)
        })
        .await?;

    Ok(Json(serde_json::json!({ "updated": done })))
}

/// `POST /api/v1/spaces/{id}/rotate/{rid}/commit`
pub async fn rotate_commit(
    State(st): State<AppState>,
    auth: AuthUser,
    Path((space_id, rotate_id)): Path<(String, String)>,
) -> AppResult<Json<serde_json::Value>> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    let now = db::now_iso();
    let actor = auth.id.clone();

    let new_kv = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;

            let (status, new_kv): (String, i64) = tx.query_row(
                "SELECT status, new_key_version FROM rotation WHERE id = ?1 AND space_id = ?2",
                rusqlite::params![rotate_id, space_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if status != "in_progress" {
                return Err(AppError::BadRequest("轮换会话已结束".into()));
            }

            // 仍有卡片停留在旧密钥版本 → 不能 commit，否则那些卡永久解不开
            let stale: i64 = tx.query_row(
                "SELECT COUNT(*) FROM item WHERE space_id = ?1 AND deleted_seq IS NULL AND key_version < ?2",
                rusqlite::params![space_id, new_kv],
                |r| r.get(0),
            )?;
            if stale > 0 {
                return Err(AppError::Conflict(format!(
                    "还有 {stale} 张卡片未重新加密，不能提交"
                )));
            }

            // 同样必须校验成员：如果还有人拿着旧密钥封装，commit 之后
            // 他解不开任何新数据，而服务端看起来一切正常——这类错误
            // 只有等当事人打开客户端才会暴露。
            let stale_members: i64 = tx.query_row(
                "SELECT COUNT(*) FROM space_member
                 WHERE space_id = ?1 AND revoked_at IS NULL AND key_version < ?2",
                rusqlite::params![space_id, new_kv],
                |r| r.get(0),
            )?;
            if stale_members > 0 {
                return Err(AppError::Conflict(format!(
                    "还有 {stale_members} 个成员未收到新密钥，不能提交"
                )));
            }

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "UPDATE space SET key_version = ?1, locked = 0, updated_at = ?2, seq = ?3 WHERE id = ?4",
                rusqlite::params![new_kv, now, seq, space_id],
            )?;

            tx.execute(
                "UPDATE rotation SET status = 'done', updated_at = ?1 WHERE id = ?2",
                rusqlite::params![now, rotate_id],
            )?;

            tx.execute(
                "INSERT INTO audit_log (id, actor_user_id, action, space_id, ok, created_at)
                 VALUES (?1, ?2, 'space.rotate', ?3, 1, ?4)",
                rusqlite::params![uuid::Uuid::new_v4().to_string(), actor, space_id, now],
            )?;

            tx.commit()?;
            Ok(new_kv)
        })
        .await?;

    Ok(Json(serde_json::json!({ "key_version": new_kv })))
}

/// `POST /api/v1/spaces/{id}/rotate/{rid}/abort`
pub async fn rotate_abort(
    State(st): State<AppState>,
    auth: AuthUser,
    Path((space_id, rotate_id)): Path<(String, String)>,
) -> AppResult<StatusCode> {
    deny_web(&auth)?;
    ensure_admin(&auth)?;

    let now = db::now_iso();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;
            tx.execute(
                "UPDATE space SET locked = 0, updated_at = ?1 WHERE id = ?2",
                rusqlite::params![now, space_id],
            )?;
            tx.execute(
                "UPDATE rotation SET status = 'aborted', updated_at = ?1 WHERE id = ?2",
                rusqlite::params![now, rotate_id],
            )?;
            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(StatusCode::NO_CONTENT)
}
