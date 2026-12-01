//! mimaguanli 服务端库。
//!
//! 抽出 lib 是为了让集成测试能直接构建路由，而不必真的监听端口。
//!
//! # 责任边界
//!
//! 本 crate **只存密文**。依赖里刻意不包含 `chacha20poly1305` / `x25519-dalek`
//! 的解密能力——服务端不存在解密路径，这是编译期约束而非口头约定。

pub mod config;
pub mod db;
pub mod error;
pub mod routes;
pub mod state;

pub use config::Config;
pub use state::AppState;

use axum::{
    extract::{Request, State},
    http::header,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, patch, post, put},
    Router,
};
use tower_http::services::{ServeDir, ServeFile};

use crate::error::AppError;

/// 构建完整的路由。
pub fn build_router(state: AppState) -> Router {
    let api = Router::new()
        // 认证
        .route("/auth/prelogin", post(routes::auth::prelogin))
        .route("/auth/status", get(routes::auth::status))
        .route("/auth/register", post(routes::auth::register))
        .route("/auth/login", post(routes::auth::login))
        .route("/auth/logout", post(routes::auth::logout))
        .route("/auth/me", get(routes::auth::me))
        // 空间
        .route(
            "/spaces",
            get(routes::spaces::list_spaces).post(routes::spaces::create_space),
        )
        .route(
            "/spaces/{id}",
            patch(routes::spaces::update_space).delete(routes::spaces::delete_space),
        )
        .route(
            "/spaces/{id}/members",
            get(routes::spaces::list_members).post(routes::spaces::add_member),
        )
        .route(
            "/spaces/{id}/members/{uid}",
            patch(routes::spaces::update_member).delete(routes::spaces::remove_member),
        )
        // 密钥轮换
        .route(
            "/spaces/{id}/rotate/begin",
            post(routes::spaces::rotate_begin),
        )
        .route(
            "/spaces/{id}/rotate/{rid}/items",
            post(routes::spaces::rotate_items),
        )
        .route(
            "/spaces/{id}/rotate/{rid}/members",
            post(routes::spaces::rotate_members),
        )
        .route(
            "/spaces/{id}/rotate/{rid}/commit",
            post(routes::spaces::rotate_commit),
        )
        .route(
            "/spaces/{id}/rotate/{rid}/abort",
            post(routes::spaces::rotate_abort),
        )
        // 卡片
        .route("/items", post(routes::items::create_item))
        .route(
            "/items/{id}",
            put(routes::items::update_item).delete(routes::items::delete_item),
        )
        .route("/items/{id}/history", get(routes::items::item_history))
        // 同步
        .route("/sync/changes", get(routes::sync::sync_changes))
        .route("/sync/state", get(routes::sync::sync_state))
        .route("/sync/stream", get(routes::sync::sync_stream))
        // 审计
        .route("/audit", get(routes::audit::list_audit))
        .route("/audit/report", post(routes::audit::report))
        // 用户管理（管理员）
        .route(
            "/users",
            get(routes::users::list_users).post(routes::users::create_user),
        )
        .route("/users/{id}", patch(routes::users::update_user));

    let mut app = Router::new()
        .route("/healthz", get(routes::health::healthz))
        .nest("/api/v1", api);

    // Web 端静态文件与 API 同源托管（docs/08 §2）：同一个域名、同一个容器，
    // 页面与它发起的 API 请求同源，因此完全不需要 CORS。
    if let Some(dir) = &state.config.web_dir {
        let index = format!("{}/index.html", dir.trim_end_matches('/'));
        app = app.fallback_service(ServeDir::new(dir.clone()).fallback(ServeFile::new(index)));
    }

    app.layer(middleware::from_fn_with_state(state.clone(), host_guard))
        .with_state(state)
}

/// Host 头白名单校验（纵深防御，防 Host 注入）。
///
/// 只有在配置了 `PM_ALLOWED_HOSTS` 时才生效；未配置表示不校验。
async fn host_guard(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let allowed = &st.config.allowed_hosts;

    if !allowed.is_empty() {
        let host = req
            .headers()
            .get(header::HOST)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.split(':').next().unwrap_or("").to_ascii_lowercase());

        let ok = matches!(&host, Some(h) if allowed.iter().any(|a| a == h));
        if !ok {
            return AppError::Forbidden.into_response();
        }
    }

    next.run(req).await
}
