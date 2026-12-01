//! 增量同步。
//!
//! # 为什么用序号而不是时间戳
//!
//! 客户端时钟不可信：两台机器的系统时间差几分钟是常态，用户也可以手改。
//! 用 `updated_at` 做游标，一旦客户端时间落后，就会永久漏掉那段时间的变更。
//! 全局单调递增的 `seq` 没有这个问题。
//!
//! # 契约
//!
//! - `since` 之后的所有变更，分四类返回
//! - `next_seq` 是本次返回记录的最大 seq（空则等于 since）
//! - `has_more` 任意一类达到 limit 即为 true
//! - 每类各自 limit，保证单页体积可控（10 MiB 限制、60s 超时）

use axum::{
    extract::{Query, State},
    response::sse::{Event, Sse},
    Json,
};
use futures::stream::Stream;
use serde::Deserialize;
use serde_json::json;
use std::{convert::Infallible, time::Duration};

use crate::db::{self, Db};
use crate::error::AppResult;
use crate::routes::auth::AuthUser;
use crate::routes::common::b64_encode;
use crate::state::AppState;

const DEFAULT_LIMIT: i64 = 200;
const MAX_LIMIT: i64 = 200;

#[derive(Debug, Deserialize)]
pub struct SyncQuery {
    pub since: Option<i64>,
    pub limit: Option<i64>,
}

/// `GET /api/v1/sync/changes?since=&limit=`
pub async fn sync_changes(
    State(st): State<AppState>,
    auth: AuthUser,
    Query(q): Query<SyncQuery>,
) -> AppResult<Json<serde_json::Value>> {
    let since = q.since.unwrap_or(0).max(0);
    let limit = q.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);
    let uid = auth.id.clone();

    let out = st
        .db
        .call(move |c| {
            let mut items: Vec<serde_json::Value> = Vec::new();
            let mut tombstones: Vec<serde_json::Value> = Vec::new();
            let mut spaces: Vec<serde_json::Value> = Vec::new();
            let mut members: Vec<serde_json::Value> = Vec::new();

            // --- 卡片 ---
            {
                let mut stmt = c.prepare(
                    "SELECT id, space_id, blob_enc, key_version, seq FROM item
                     WHERE seq > ?1 AND deleted_seq IS NULL
                       AND space_id IN (
                         SELECT space_id FROM space_member WHERE user_id = ?2 AND revoked_at IS NULL
                       )
                     ORDER BY seq LIMIT ?3",
                )?;
                let rows = stmt.query_map(rusqlite::params![since, uid, limit], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "space_id": r.get::<_, String>(1)?,
                        "blob_enc": b64_encode(&r.get::<_, Vec<u8>>(2)?),
                        "key_version": r.get::<_, i64>(3)?,
                        "seq": r.get::<_, i64>(4)?,
                    }))
                })?;
                for r in rows {
                    items.push(r?);
                }
            }

            // --- 墓碑（被删除的卡片）---
            {
                let mut stmt = c.prepare(
                    "SELECT id, space_id, deleted_seq FROM item
                     WHERE deleted_seq > ?1
                       AND space_id IN (
                         SELECT space_id FROM space_member WHERE user_id = ?2 AND revoked_at IS NULL
                       )
                     ORDER BY deleted_seq LIMIT ?3",
                )?;
                let rows = stmt.query_map(rusqlite::params![since, uid, limit], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "space_id": r.get::<_, String>(1)?,
                        "deleted_seq": r.get::<_, i64>(2)?,
                    }))
                })?;
                for r in rows {
                    tombstones.push(r?);
                }
            }

            // --- 空间 ---
            {
                let mut stmt = c.prepare(
                    "SELECT id, name_enc, key_version, locked, seq FROM space
                     WHERE seq > ?1 AND deleted_seq IS NULL
                       AND id IN (
                         SELECT space_id FROM space_member WHERE user_id = ?2 AND revoked_at IS NULL
                       )
                     ORDER BY seq LIMIT ?3",
                )?;
                let rows = stmt.query_map(rusqlite::params![since, uid, limit], |r| {
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "name_enc": b64_encode(&r.get::<_, Vec<u8>>(1)?),
                        "key_version": r.get::<_, i64>(2)?,
                        "locked": r.get::<_, i64>(3)? != 0,
                        "seq": r.get::<_, i64>(4)?,
                    }))
                })?;
                for r in rows {
                    spaces.push(r?);
                }
            }

            // --- 成员（含「自己被撤销」的记录，客户端据此清本地明文）---
            {
                let mut stmt = c.prepare(
                    "SELECT space_id, user_id, role, enc_space_key, key_version, revoked_at, seq
                     FROM space_member
                     WHERE seq > ?1
                       AND (user_id = ?2 OR space_id IN (
                         SELECT space_id FROM space_member WHERE user_id = ?2 AND revoked_at IS NULL
                       ))
                     ORDER BY seq LIMIT ?3",
                )?;
                let rows = stmt.query_map(rusqlite::params![since, uid, limit], |r| {
                    Ok(json!({
                        "space_id": r.get::<_, String>(0)?,
                        "user_id": r.get::<_, String>(1)?,
                        "role": r.get::<_, String>(2)?,
                        "enc_space_key": b64_encode(&r.get::<_, Vec<u8>>(3)?),
                        "key_version": r.get::<_, i64>(4)?,
                        "revoked_at": r.get::<_, Option<String>>(5)?,
                        "seq": r.get::<_, i64>(6)?,
                    }))
                })?;
                for r in rows {
                    members.push(r?);
                }
            }

            let mut next_seq = since;
            for v in items
                .iter()
                .chain(&tombstones)
                .chain(&spaces)
                .chain(&members)
            {
                if let Some(s) = v
                    .get("seq")
                    .or_else(|| v.get("deleted_seq"))
                    .and_then(|x| x.as_i64())
                {
                    next_seq = next_seq.max(s);
                }
            }

            let has_more = [items.len(), tombstones.len(), spaces.len(), members.len()]
                .iter()
                .any(|&n| n as i64 >= limit);

            Ok(json!({
                "items": items,
                "tombstones": tombstones,
                "spaces": spaces,
                "members": members,
                "next_seq": next_seq,
                "has_more": has_more,
            }))
        })
        .await?;

    Ok(Json(out))
}

/// `GET /api/v1/sync/state`
pub async fn sync_state(
    State(st): State<AppState>,
    _auth: AuthUser,
) -> AppResult<Json<serde_json::Value>> {
    let seq = st.db.call(|c| Ok(db::current_seq(c)?)).await?;
    Ok(Json(json!({ "server_seq": seq })))
}

/// `GET /api/v1/sync/stream`（SSE）
///
/// 服务器端每 5 秒检查一次序号变化，有变化推 `change`，无变化每 30 秒推一次心跳。
///
/// **推送只是加速手段，正确性完全依赖 `since` 拉取。** 任何推送丢失都不能
/// 导致数据不一致。
pub async fn sync_stream(
    State(st): State<AppState>,
    auth: AuthUser,
) -> Sse<impl Stream<Item = Result<Event, Infallible>>> {
    let db = st.db.clone();
    let _ = auth;

    let initial = db.call(|c| Ok(db::current_seq(c)?)).await.unwrap_or(0);

    let stream = futures::stream::unfold((db, initial, 0u32), |(db, last_seq, tick)| async move {
        tokio::time::sleep(Duration::from_secs(5)).await;

        let current = db
            .call(|c| Ok(db::current_seq(c)?))
            .await
            .unwrap_or(last_seq);

        let next_tick = tick + 1;

        if current != last_seq {
            let ev = Event::default()
                .event("change")
                .data(json!({ "seq": current }).to_string());
            Some((Ok(ev), (db, current, 0)))
        } else if next_tick % 6 == 0 {
            // 每 6 个检查周期（30 秒）发一次心跳，防止中间设备掐断空闲连接
            let ev = Event::default()
                .event("heartbeat")
                .data(json!({ "seq": current }).to_string());
            Some((Ok(ev), (db, last_seq, next_tick)))
        } else {
            Some((
                Ok(Event::default().comment("keepalive")),
                (db, last_seq, next_tick),
            ))
        }
    });

    Sse::new(stream)
        .keep_alive(axum::response::sse::KeepAlive::new().interval(Duration::from_secs(30)))
}

/// 供测试与调试：读取当前最大序号。
#[allow(dead_code)]
pub async fn debug_current_seq(db: &Db) -> i64 {
    db.call(|c| Ok(db::current_seq(c)?)).await.unwrap_or(0)
}
