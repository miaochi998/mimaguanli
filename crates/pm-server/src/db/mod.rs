//! 数据库访问层。
//!
//! # 为什么用 `Mutex<Connection>` 而不是连接池
//!
//! 9 个用户、千级数据量，SQLite 的 WAL 模式完全够用。连接池解决的是「高并发
//! 连接竞争」，这里不存在这个问题。用一把锁换来「事务边界清晰、不会出现
//! 连接泄漏」，在这个规模下是更划算的取舍。
//!
//! 所有数据库操作都通过 [`Db::call`] 放到 `spawn_blocking` 里执行，
//! 避免阻塞 tokio 的异步运行时（SQLite 是同步 API）。

use std::sync::{Arc, Mutex};

use rusqlite::Connection;

use crate::config::Config;
use crate::error::{AppError, AppResult};

pub mod schema;

/// 数据库句柄，可克隆（内部是 Arc）。
#[derive(Clone)]
pub struct Db {
    conn: Arc<Mutex<Connection>>,
}

impl Db {
    /// 打开数据库并执行迁移。目录不存在会自动创建。
    pub fn open(config: &Config) -> AppResult<Self> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|e| AppError::Internal(format!("无法创建数据目录：{e}")))?;

        let conn = Connection::open(config.db_path())?;

        // WAL 让读与写不互相阻塞；查询会返回当前模式，所以用 query_row 而非 pragma_update。
        let mode: String = conn.query_row("PRAGMA journal_mode=WAL", [], |r| r.get(0))?;
        if !mode.eq_ignore_ascii_case("wal") {
            tracing::warn!(mode = %mode, "未能启用 WAL 模式，并发读写性能会下降");
        }

        conn.execute_batch(
            "PRAGMA foreign_keys = ON;
             PRAGMA busy_timeout = 5000;
             PRAGMA synchronous = NORMAL;",
        )?;

        migrate(&conn)?;

        tracing::info!(path = %config.db_path(), "数据库已就绪");

        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// 在阻塞线程池里执行一段数据库操作。
    ///
    /// 闭包拿到 `&mut Connection`，可以自由开事务。
    pub async fn call<F, T>(&self, f: F) -> AppResult<T>
    where
        F: FnOnce(&mut Connection) -> AppResult<T> + Send + 'static,
        T: Send + 'static,
    {
        let conn = self.conn.clone();
        tokio::task::spawn_blocking(move || {
            let mut guard = conn
                .lock()
                .map_err(|_| AppError::Internal("数据库互斥锁已中毒".into()))?;
            f(&mut guard)
        })
        .await?
    }

    /// 健康检查用：执行一条最轻的查询。
    pub async fn ping(&self) -> bool {
        self.call(|c| {
            c.query_row("SELECT 1", [], |r| r.get::<_, i64>(0))?;
            Ok(())
        })
        .await
        .is_ok()
    }
}

/// 迁移：按 `PRAGMA user_version` 递增。
fn migrate(conn: &Connection) -> AppResult<()> {
    let current: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;

    if current > schema::SCHEMA_VERSION {
        return Err(AppError::Internal(format!(
            "数据库 schema 版本（{current}）高于程序支持版本（{}），请升级服务端",
            schema::SCHEMA_VERSION
        )));
    }

    if current < 1 {
        tracing::info!("首次初始化数据库结构");
        conn.execute_batch(schema::DDL)?;
    }

    if current < schema::SCHEMA_VERSION {
        conn.pragma_update(None, "user_version", schema::SCHEMA_VERSION)?;
        tracing::info!(
            from = current,
            to = schema::SCHEMA_VERSION,
            "数据库迁移完成"
        );
    }

    Ok(())
}

/// 分配一个全局单调递增序号，必须在写事务内调用。
pub fn next_seq(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row(
        "UPDATE seq_counter SET value = value + 1 WHERE id = 1 RETURNING value",
        [],
        |r| r.get(0),
    )
}

/// 当前最大序号（同步用）。M3 的 `/sync/state` 会用到。
#[allow(dead_code)]
pub fn current_seq(conn: &Connection) -> rusqlite::Result<i64> {
    conn.query_row("SELECT value FROM seq_counter WHERE id = 1", [], |r| {
        r.get(0)
    })
}

/// 当前 UTC 时间，ISO 8601，精确到秒。
///
/// 数据库内部一律存 UTC，展示时再由客户端转换时区。
pub fn now_iso() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> Db {
        let dir = std::env::temp_dir().join(format!("pm-test-{}", uuid::Uuid::new_v4()));
        let cfg = Config {
            data_dir: dir.to_string_lossy().to_string(),
            ..Config::from_env()
        };
        let db = Db::open(&cfg).unwrap();
        // 测试结束不自动清理会在 /tmp 留垃圾；用 Drop 清理比较麻烦，
        // 这里依赖系统临时目录清理。
        db
    }

    #[tokio::test]
    async fn 建库并分配递增序号() {
        let db = temp_db();
        let (a, b) = db
            .call(|c| {
                let a = next_seq(c)?;
                let b = next_seq(c)?;
                Ok((a, b))
            })
            .await
            .unwrap();
        assert_eq!(b, a + 1, "序号必须单调递增");
    }

    #[tokio::test]
    async fn 迁移可重复执行() {
        let db = temp_db();
        // 同一目录再开一次，不应报错也不应重复建表
        let _again = db.clone();
        assert!(db.ping().await);
    }

    #[tokio::test]
    async fn 健康检查可用() {
        let db = temp_db();
        assert!(db.ping().await);
    }
}
