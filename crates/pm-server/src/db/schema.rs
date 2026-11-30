//! 服务端数据库结构定义。
//!
//! 与 `docs/02-数据模型.md` 完全一致。任何改动都必须先改文档、再改这里，
//! 并且递增 `SCHEMA_VERSION` 同时提供迁移。
//!
//! # 铁律
//!
//! **这里没有任何一列存明文业务内容。** 空间名、卡片标题、字段值全部是密文 blob。
//! 明文列只有：主键、外键、时间戳、序号、角色、状态，以及登录必需的身份字段。

/// 当前 schema 版本，存在 `PRAGMA user_version` 里。
pub const SCHEMA_VERSION: i64 = 1;

pub const DDL: &str = r#"
-- 全局单调递增序号：增量同步的唯一游标来源。
-- 不用时间戳，因为客户端时钟不同步。
CREATE TABLE IF NOT EXISTS seq_counter (
  id    INTEGER PRIMARY KEY CHECK (id = 1),
  value INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO seq_counter (id, value) VALUES (1, 0);

-- 用户
CREATE TABLE IF NOT EXISTS user (
  id            TEXT PRIMARY KEY,
  employee_no   TEXT NOT NULL UNIQUE,
  email         TEXT NOT NULL UNIQUE,
  display_name  TEXT NOT NULL,
  role          TEXT NOT NULL DEFAULT 'member',
  status        TEXT NOT NULL DEFAULT 'active',

  kdf_salt      BLOB NOT NULL,
  kdf_params    TEXT NOT NULL,
  auth_key_hash BLOB NOT NULL,
  recovery_proof_hash BLOB NOT NULL,

  public_key    BLOB NOT NULL,
  enc_private_key BLOB NOT NULL,
  enc_master_for_recovery BLOB NOT NULL,

  totp_secret   BLOB,
  totp_enabled  INTEGER NOT NULL DEFAULT 0,

  seq           INTEGER NOT NULL,
  created_at    TEXT NOT NULL,
  updated_at    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_user_seq ON user(seq);

-- 空间
CREATE TABLE IF NOT EXISTS space (
  id           TEXT PRIMARY KEY,
  name_enc     BLOB NOT NULL,
  key_version  INTEGER NOT NULL DEFAULT 1,
  locked       INTEGER NOT NULL DEFAULT 0,
  created_by   TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL,
  seq          INTEGER NOT NULL,
  deleted_seq  INTEGER
);
CREATE INDEX IF NOT EXISTS idx_space_seq ON space(seq);

-- 空间成员
CREATE TABLE IF NOT EXISTS space_member (
  space_id      TEXT NOT NULL,
  user_id       TEXT NOT NULL,
  role          TEXT NOT NULL,
  enc_space_key BLOB NOT NULL,
  key_version   INTEGER NOT NULL,
  granted_by    TEXT NOT NULL,
  granted_at    TEXT NOT NULL,
  revoked_at    TEXT,
  seq           INTEGER NOT NULL,
  PRIMARY KEY (space_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_member_user ON space_member(user_id);
CREATE INDEX IF NOT EXISTS idx_member_seq  ON space_member(seq);

-- 卡片（整卡密文）
CREATE TABLE IF NOT EXISTS item (
  id           TEXT PRIMARY KEY,
  space_id     TEXT NOT NULL,
  blob_enc     BLOB NOT NULL,
  key_version  INTEGER NOT NULL,
  created_by   TEXT NOT NULL,
  created_at   TEXT NOT NULL,
  updated_at   TEXT NOT NULL,
  seq          INTEGER NOT NULL,
  deleted_seq  INTEGER
);
CREATE INDEX IF NOT EXISTS idx_item_space ON item(space_id);
CREATE INDEX IF NOT EXISTS idx_item_seq   ON item(seq);
CREATE INDEX IF NOT EXISTS idx_item_del   ON item(deleted_seq);

-- 历史版本（整卡快照，同样密文）
CREATE TABLE IF NOT EXISTS item_history (
  id          TEXT PRIMARY KEY,
  item_id     TEXT NOT NULL,
  space_id    TEXT NOT NULL,
  blob_enc    BLOB NOT NULL,
  key_version INTEGER NOT NULL,
  changed_by  TEXT NOT NULL,
  created_at  TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_hist_item ON item_history(item_id);

-- 审计（只记元数据，绝不记明文）
CREATE TABLE IF NOT EXISTS audit_log (
  id            TEXT PRIMARY KEY,
  actor_user_id TEXT,
  action        TEXT NOT NULL,
  space_id      TEXT,
  item_id       TEXT,
  ip            TEXT,
  ua            TEXT,
  ok            INTEGER NOT NULL,
  detail        TEXT,
  created_at    TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_audit_time  ON audit_log(created_at);
CREATE INDEX IF NOT EXISTS idx_audit_actor ON audit_log(actor_user_id);

-- 会话（只存 token 的 SHA-256）
CREATE TABLE IF NOT EXISTS session (
  id          TEXT PRIMARY KEY,
  user_id     TEXT NOT NULL,
  token_hash  BLOB NOT NULL UNIQUE,
  device_id   TEXT,
  device_type TEXT NOT NULL DEFAULT 'desktop',
  created_at  TEXT NOT NULL,
  last_used_at TEXT NOT NULL,
  expires_at  TEXT NOT NULL,
  revoked     INTEGER NOT NULL DEFAULT 0
);
CREATE INDEX IF NOT EXISTS idx_session_user ON session(user_id);

-- 设备
CREATE TABLE IF NOT EXISTS device (
  id           TEXT PRIMARY KEY,
  user_id      TEXT NOT NULL,
  name         TEXT NOT NULL,
  os           TEXT,
  created_at   TEXT NOT NULL,
  last_seen_at TEXT,
  revoked      INTEGER NOT NULL DEFAULT 0
);

-- 登录限速（应用层实现，反代不限速）
CREATE TABLE IF NOT EXISTS login_limit (
  key          TEXT PRIMARY KEY,
  fail_count   INTEGER NOT NULL DEFAULT 0,
  window_start TEXT,
  locked_until TEXT
);

-- 空间密钥轮换会话
CREATE TABLE IF NOT EXISTS rotation (
  id              TEXT PRIMARY KEY,
  space_id        TEXT NOT NULL,
  new_key_version INTEGER NOT NULL,
  status          TEXT NOT NULL,
  created_at      TEXT NOT NULL,
  updated_at      TEXT NOT NULL
);
"#;
