//! 启动配置：全部来自环境变量，带安全默认值。

use std::env;

#[derive(Debug, Clone)]
pub struct Config {
    /// 数据目录，SQLite 与备份都放这里。
    pub data_dir: String,
    /// 监听地址。
    pub listen_addr: String,
    /// 日志级别。
    pub log_level: String,
    /// 日志格式：json（生产）/ text（人工排查）。
    pub log_format: String,
    /// Web 静态文件目录。为空表示不托管 Web 端（纯 API 模式）。
    pub web_dir: Option<String>,
    /// 会话有效期（小时）。
    pub session_ttl_hours: i64,
    /// 允许的 Host 头白名单（防 Host 注入）。空表示不校验。
    pub allowed_hosts: Vec<String>,
}

impl Config {
    pub fn from_env() -> Self {
        Self {
            data_dir: env_or("PM_DATA_DIR", "./data"),
            listen_addr: env_or("PM_LISTEN_ADDR", "127.0.0.1:8080"),
            log_level: env_or("PM_LOG_LEVEL", "info"),
            log_format: env_or("PM_LOG_FORMAT", "text"),
            web_dir: env::var("PM_WEB_DIR").ok().filter(|s| !s.is_empty()),
            session_ttl_hours: env_parse("PM_SESSION_TTL_HOURS", 12),
            allowed_hosts: env::var("PM_ALLOWED_HOSTS")
                .unwrap_or_default()
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect(),
        }
    }

    pub fn db_path(&self) -> String {
        format!("{}/pm.db", self.data_dir.trim_end_matches('/'))
    }

    /// 备份目录。M9（备份功能）使用。
    #[allow(dead_code)]
    pub fn backup_dir(&self) -> String {
        format!("{}/backup", self.data_dir.trim_end_matches('/'))
    }
}

fn env_or(key: &str, default: &str) -> String {
    env::var(key).unwrap_or_else(|_| default.to_string())
}

fn env_parse<T: std::str::FromStr>(key: &str, default: T) -> T {
    env::var(key)
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(default)
}
