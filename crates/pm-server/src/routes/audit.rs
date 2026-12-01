//! 审计查询与客户端上报。
//!
//! # 零知识下的审计能力上限
//!
//! 服务端看不到「用户是否真的展开了某张卡片的密码」——解密发生在客户端。
//! 所以 `view.secret` / `copy.secret` 只能靠客户端**主动上报**。
//!
//! 这意味着：**审计是追溯手段，不是阻断手段。** 恶意员工可以不报。
//! 这一点必须对管理者说清楚，否则会误以为审计能拦住泄密。

use axum::{
    extract::{Query, State},
    http::StatusCode,
    Json,
};
use serde::Deserialize;

use crate::error::{AppError, AppResult};
use crate::routes::auth::AuthUser;
use crate::routes::common::ensure_admin;
use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct AuditQuery {
    pub from: Option<String>,
    pub to: Option<String>,
    pub actor: Option<String>,
    pub space_id: Option<String>,
    pub item_id: Option<String>,
    pub limit: Option<i64>,
    pub offset: Option<i64>,
}

/// `GET /api/v1/audit`（仅管理员）
pub async fn list_audit(
    State(st): State<AppState>,
    auth: AuthUser,
    Query(q): Query<AuditQuery>,
) -> AppResult<Json<serde_json::Value>> {
    ensure_admin(&auth)?;

    let limit = q.limit.unwrap_or(100).clamp(1, 500);
    let offset = q.offset.unwrap_or(0).max(0);
    let from = q
        .from
        .clone()
        .unwrap_or_else(|| "0000-01-01T00:00:00Z".into());
    let to =
        q.to.clone()
            .unwrap_or_else(|| "9999-12-31T23:59:59Z".into());
    let actor = q.actor.clone();
    let space_id = q.space_id.clone();
    let item_id = q.item_id.clone();

    let entries = st
        .db
        .call(move |c| {
            let mut stmt = c.prepare(
                "SELECT a.id, a.actor_user_id, u.display_name, a.action, a.space_id,
                        a.item_id, a.ip, a.ua, a.ok, a.detail, a.created_at
                 FROM audit_log a LEFT JOIN user u ON u.id = a.actor_user_id
                 WHERE a.created_at >= ?1 AND a.created_at <= ?2
                   AND (?3 IS NULL OR a.actor_user_id = ?3)
                   AND (?4 IS NULL OR a.space_id = ?4)
                   AND (?5 IS NULL OR a.item_id = ?5)
                 ORDER BY a.created_at DESC
                 LIMIT ?6 OFFSET ?7",
            )?;

            let rows = stmt.query_map(
                rusqlite::params![from, to, actor, space_id, item_id, limit, offset],
                |r| {
                    Ok(serde_json::json!({
                        "id": r.get::<_, String>(0)?,
                        "actor_user_id": r.get::<_, Option<String>>(1)?,
                        "actor": r.get::<_, Option<String>>(2)?,
                        "action": r.get::<_, String>(3)?,
                        "space_id": r.get::<_, Option<String>>(4)?,
                        "item_id": r.get::<_, Option<String>>(5)?,
                        "ip": r.get::<_, Option<String>>(6)?,
                        "ua": r.get::<_, Option<String>>(7)?,
                        "ok": r.get::<_, i64>(8)? != 0,
                        "detail": r.get::<_, Option<String>>(9)?,
                        "created_at": r.get::<_, String>(10)?,
                    }))
                },
            )?;

            let mut out = Vec::new();
            for r in rows {
                out.push(r?);
            }
            Ok(out)
        })
        .await?;

    Ok(Json(
        serde_json::json!({ "entries": entries, "limit": limit, "offset": offset }),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ReportReq {
    pub action: String,
    pub space_id: Option<String>,
    pub item_id: Option<String>,
}

/// `POST /api/v1/audit/report`
///
/// 客户端主动上报敏感操作（展开了密码明文、复制了密码）。
pub async fn report(
    State(st): State<AppState>,
    auth: AuthUser,
    Json(req): Json<ReportReq>,
) -> AppResult<StatusCode> {
    // 只接受白名单动作，避免客户端灌任意 action 污染审计
    if req.action != "view.secret" && req.action != "copy.secret" {
        return Err(AppError::BadRequest("不支持的审计动作".into()));
    }

    let action = req.action.clone();
    let space_id = req.space_id.clone();
    let item_id = req.item_id.clone();
    let actor = auth.id.clone();
    let now = crate::db::now_iso();

    st.db
        .call(move |c| {
            c.execute(
                "INSERT INTO audit_log (id, actor_user_id, action, space_id, item_id, ok, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6)",
                rusqlite::params![
                    uuid::Uuid::new_v4().to_string(),
                    actor,
                    action,
                    space_id,
                    item_id,
                    now,
                ],
            )?;
            Ok(())
        })
        .await?;

    Ok(StatusCode::NO_CONTENT)
}
