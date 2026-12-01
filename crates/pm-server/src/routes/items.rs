//! 卡片（item）接口。
//!
//! 卡片内容整体加密后作为单个 blob 上传，服务端不知道里面有几个字段、
//! 有没有密码——它只是一个密文块。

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
    b64_decode, b64_encode, ensure_can_write, ensure_not_locked, require_member,
};
use crate::state::AppState;

/// 单卡密文上限。超过这个尺寸视为异常（正常卡片约 1 KB）。
const MAX_BLOB: usize = 65_536;

fn validate_blob(s: &str) -> AppResult<Vec<u8>> {
    let blob = b64_decode(s)?;
    if blob.is_empty() {
        return Err(AppError::BadRequest("卡片密文为空".into()));
    }
    if blob.len() > MAX_BLOB {
        return Err(AppError::PayloadTooLarge);
    }
    Ok(blob)
}

#[derive(Debug, Deserialize)]
pub struct CreateItemReq {
    pub id: String,
    pub space_id: String,
    pub blob_enc: String,
    pub key_version: i64,
    #[serde(default)]
    pub client_op_id: Option<String>,
}

/// `POST /api/v1/items`
///
/// 幂等：卡片 id 由客户端生成，重复提交同一 id 不会产生重复卡片，
/// 只是返回已有的 seq。这样网络超时重试是安全的。
pub async fn create_item(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(req): Json<CreateItemReq>,
) -> AppResult<(StatusCode, Json<serde_json::Value>)> {
    uuid::Uuid::parse_str(&req.id)
        .map_err(|_| AppError::BadRequest("item id 必须是 UUID".into()))?;

    let perm = require_member(&st.db, &req.space_id, &auth).await?;
    ensure_can_write(&perm)?;
    ensure_not_locked(&perm)?;

    let blob = validate_blob(&req.blob_enc)?;
    let now = db::now_iso();
    let created_by = auth.id.clone();
    let item_id = req.id.clone();
    let space_id = req.space_id.clone();
    let key_version = req.key_version;
    let id_for_resp = item_id.clone();

    let (seq, created) = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;

            let seq = db::next_seq(&tx)?;
            let n = tx.execute(
                "INSERT OR IGNORE INTO item (id, space_id, blob_enc, key_version, created_by,
                                             created_at, updated_at, seq)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6, ?7)",
                rusqlite::params![item_id, space_id, blob, key_version, created_by, now, seq],
            )?;

            let seq = if n == 0 {
                // 已存在（重试）：回读现有序号
                tx.query_row("SELECT seq FROM item WHERE id = ?1", [&item_id], |r| {
                    r.get(0)
                })?
            } else {
                seq
            };

            tx.commit()?;
            Ok((seq, n > 0))
        })
        .await?;

    let status = if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };

    Ok((
        status,
        Json(serde_json::json!({ "id": id_for_resp, "seq": seq })),
    ))
}

#[derive(Debug, Deserialize)]
pub struct UpdateItemReq {
    pub blob_enc: String,
    pub key_version: i64,
    /// 乐观锁：客户端看到的该卡片 seq。
    pub base_seq: i64,
    #[serde(default)]
    pub client_op_id: Option<String>,
}

/// `PUT /api/v1/items/{id}`
///
/// 乐观锁：`base_seq` 不匹配返回 409，并把服务端当前密文一并返回，
/// 让客户端展示两个版本让用户选择——**不做「最后写入赢」**。
pub async fn update_item(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(item_id): Path<String>,
    Json(req): Json<UpdateItemReq>,
) -> AppResult<Json<serde_json::Value>> {
    let blob = validate_blob(&req.blob_enc)?;
    let now = db::now_iso();
    let now_for_db = now.clone();
    let actor = auth.id.clone();
    let uid = auth.id.clone();
    let base_seq = req.base_seq;
    let key_version = req.key_version;
    let space_id_for_check = item_id.clone();

    let result = st
        .db
        .call(move |c| {
            let tx = c.transaction()?;

            // 找到卡片所属空间并校验权限
            let (space_id, cur_seq, cur_blob): (String, i64, Vec<u8>) = tx
                .query_row(
                    "SELECT space_id, seq, blob_enc FROM item WHERE id = ?1 AND deleted_seq IS NULL",
                    [&space_id_for_check],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(|_| AppError::NotFound)?;

            let perm = check_perm(&tx, &space_id, &uid)?;
            if perm != "write" {
                return Err(AppError::Forbidden);
            }
            let locked: i64 = tx.query_row(
                "SELECT locked FROM space WHERE id = ?1",
                [&space_id],
                |r| r.get(0),
            )?;
            if locked != 0 {
                return Err(AppError::SpaceLocked);
            }

            if cur_seq != base_seq {
                // 冲突：把服务端当前版本带回去
                return Ok(Err((cur_seq, b64_encode(&cur_blob))));
            }

            // 旧版本入历史（保留最近 20 条）
            tx.execute(
                "INSERT INTO item_history (id, item_id, space_id, blob_enc, key_version, changed_by, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
                rusqlite::params![
                    uuid::Uuid::new_v4().to_string(),
                    space_id,
                    space_id,
                    cur_blob,
                    key_version,
                    actor,
                    now_for_db.clone()
                ],
            )?;
            tx.execute(
                "DELETE FROM item_history WHERE item_id = ?1 AND id NOT IN (
                   SELECT id FROM item_history WHERE item_id = ?1 ORDER BY created_at DESC LIMIT 20
                 )",
                [&space_id_for_check],
            )?;

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "UPDATE item SET blob_enc = ?1, key_version = ?2, seq = ?3, updated_at = ?4
                 WHERE id = ?5",
                rusqlite::params![blob, key_version, seq, now_for_db, space_id_for_check],
            )?;

            tx.commit()?;
            Ok(Ok(seq))
        })
        .await?;

    match result {
        Ok(seq) => Ok(Json(serde_json::json!({ "seq": seq, "updated_at": now }))),
        Err((cur_seq, cur_blob)) => Ok(Json(serde_json::json!({
            "error": {
                "code": "conflict",
                "message": "这张卡片在别处被修改过",
                "server_seq": cur_seq,
                "server_blob_enc": cur_blob
            }
        }))),
    }
}

/// `DELETE /api/v1/items/{id}`
pub async fn delete_item(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(item_id): Path<String>,
) -> AppResult<StatusCode> {
    let uid = auth.id.clone();
    let item = item_id.clone();

    st.db
        .call(move |c| {
            let tx = c.transaction()?;

            let space_id: String = tx
                .query_row(
                    "SELECT space_id FROM item WHERE id = ?1 AND deleted_seq IS NULL",
                    [&item],
                    |r| r.get(0),
                )
                .map_err(|_| AppError::NotFound)?;

            let perm = check_perm(&tx, &space_id, &uid)?;
            if perm != "write" {
                return Err(AppError::Forbidden);
            }

            let seq = db::next_seq(&tx)?;
            tx.execute(
                "UPDATE item SET deleted_seq = ?1, seq = ?1, blob_enc = x'' WHERE id = ?2",
                rusqlite::params![seq, item],
            )?;
            // 删除后不留历史：否则「删了但历史里还在」
            tx.execute("DELETE FROM item_history WHERE item_id = ?1", [&item])?;

            tx.commit()?;
            Ok(())
        })
        .await?;

    Ok(StatusCode::NO_CONTENT)
}

/// `GET /api/v1/items/{id}/history`
pub async fn item_history(
    State(st): State<AppState>,
    auth: AuthUser,
    Path(item_id): Path<String>,
) -> AppResult<Json<serde_json::Value>> {
    let uid = auth.id.clone();
    let item = item_id.clone();

    let versions = st
        .db
        .call(move |c| {
            let space_id: String = c
                .query_row("SELECT space_id FROM item WHERE id = ?1", [&item], |r| {
                    r.get(0)
                })
                .map_err(|_| AppError::NotFound)?;

            let _ = check_perm(c, &space_id, &uid)?;

            let mut stmt = c.prepare(
                "SELECT h.id, h.blob_enc, h.key_version, u.display_name, h.created_at
                 FROM item_history h LEFT JOIN user u ON u.id = h.changed_by
                 WHERE h.item_id = ?1 ORDER BY h.created_at DESC",
            )?;
            let rows = stmt.query_map([&item], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "blob_enc": b64_encode(&r.get::<_, Vec<u8>>(1)?),
                    "key_version": r.get::<_, i64>(2)?,
                    "changed_by": r.get::<_, Option<String>>(3)?,
                    "created_at": r.get::<_, String>(4)?,
                }))
            })?;

            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?;

    Ok(Json(serde_json::json!({ "versions": versions })))
}

/// 查询某用户在某空间的角色。非成员返回 Forbidden。
fn check_perm(c: &rusqlite::Connection, space_id: &str, user_id: &str) -> AppResult<String> {
    let mut stmt = c.prepare(
        "SELECT role FROM space_member
         WHERE space_id = ?1 AND user_id = ?2 AND revoked_at IS NULL",
    )?;
    let mut rows = stmt.query(rusqlite::params![space_id, user_id])?;
    match rows.next()? {
        Some(r) => Ok(r.get(0)?),
        None => Err(AppError::Forbidden),
    }
}

/// 供其他模块复用：读取卡片所属空间。
#[allow(dead_code)]
pub async fn item_space(db: &Db, item_id: &str) -> AppResult<Option<String>> {
    let id = item_id.to_string();
    db.call(move |c| {
        Ok(
            c.query_row("SELECT space_id FROM item WHERE id = ?1", [id], |r| {
                r.get(0)
            })
            .ok(),
        )
    })
    .await
}
