//! 统一错误类型与响应格式。
//!
//! 与 `docs/04-REST-API.md` §0.3 的错误契约一致：
//! ```json
//! { "error": { "code": "rate_limited", "message": "...", "retry_after": 45 } }
//! ```

use axum::{
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde_json::json;

// 其中若干变体（NotFound / Conflict / AccountLocked / SpaceLocked / PayloadTooLarge）
// 由 M3 的空间与卡片接口使用。提前定义是为了让错误契约一次成型，
// 避免后续每加一个接口就改一次错误映射。
#[allow(dead_code)]
#[derive(Debug, thiserror::Error)]
pub enum AppError {
    #[error("未认证")]
    Unauthorized,

    #[error("凭证无效")]
    InvalidCredentials,

    #[error("无权限")]
    Forbidden,

    #[error("未找到")]
    NotFound,

    #[error("参数错误")]
    BadRequest(String),

    #[error("冲突：{0}")]
    Conflict(String),

    #[error("自助注册已关闭")]
    RegistrationClosed,

    #[error("账号已锁定")]
    AccountLocked,

    #[error("空间正在轮换密钥")]
    SpaceLocked,

    #[error("请求体过大")]
    PayloadTooLarge,

    #[error("触发限速")]
    RateLimited { retry_after: u64 },

    /// 内部错误。**对外只回「内部错误」，细节只进日志。**
    #[error("内部错误：{0}")]
    Internal(String),
}

impl AppError {
    fn code(&self) -> &'static str {
        match self {
            Self::Unauthorized => "unauthorized",
            Self::InvalidCredentials => "invalid_credentials",
            Self::Forbidden => "forbidden",
            Self::NotFound => "not_found",
            Self::BadRequest(_) => "bad_request",
            Self::Conflict(_) => "conflict",
            Self::RegistrationClosed => "registration_closed",
            Self::AccountLocked => "account_locked",
            Self::SpaceLocked => "space_locked",
            Self::PayloadTooLarge => "payload_too_large",
            Self::RateLimited { .. } => "rate_limited",
            Self::Internal(_) => "internal",
        }
    }

    fn status(&self) -> StatusCode {
        match self {
            Self::Unauthorized | Self::InvalidCredentials => StatusCode::UNAUTHORIZED,
            Self::Forbidden | Self::RegistrationClosed => StatusCode::FORBIDDEN,
            Self::NotFound => StatusCode::NOT_FOUND,
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Conflict(_) => StatusCode::CONFLICT,
            Self::AccountLocked | Self::SpaceLocked => StatusCode::LOCKED,
            Self::PayloadTooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::RateLimited { .. } => StatusCode::TOO_MANY_REQUESTS,
            Self::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        // 内部错误的细节绝不外泄，只写日志。
        if let Self::Internal(detail) = &self {
            tracing::error!(error = %detail, "内部错误");
        }

        let status = self.status();
        let mut body = json!({
            "error": {
                "code": self.code(),
                "message": self.to_string(),
            }
        });

        if let Self::RateLimited { retry_after } = self {
            body["error"]["retry_after"] = json!(retry_after);
        }

        let mut resp = (status, Json(body)).into_response();
        resp.headers_mut()
            .insert(header::CACHE_CONTROL, "no-store".parse().unwrap());

        if let Self::RateLimited { retry_after } = self {
            resp.headers_mut().insert(
                header::RETRY_AFTER,
                retry_after.to_string().parse().unwrap(),
            );
        }

        resp
    }
}

/// 数据库错误统一转内部错误。
impl From<rusqlite::Error> for AppError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Internal(format!("sqlite: {e}"))
    }
}

/// 后台任务 join 失败。
impl From<tokio::task::JoinError> for AppError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::Internal(format!("blocking task: {e}"))
    }
}

pub type AppResult<T> = Result<T, AppError>;
