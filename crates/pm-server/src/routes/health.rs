//! 健康检查。
//!
//! 供 Docker `HEALTHCHECK`、Portainer 探活、以及运维手工 `curl` 使用。
//!
//! 要求：**2 秒内返回，不触碰任何加密数据，不查业务表。**

use axum::{extract::State, http::StatusCode, response::IntoResponse, Json};
use serde_json::json;

use crate::state::AppState;

pub async fn healthz(State(st): State<AppState>) -> impl IntoResponse {
    let db_ok = st.db.ping().await;

    let body = json!({
        "status": if db_ok { "ok" } else { "degraded" },
        "version": env!("CARGO_PKG_VERSION"),
        "db": if db_ok { "ok" } else { "error" },
        "uptime_s": st.started_at.elapsed().as_secs(),
    });

    let code = if db_ok {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };

    (code, Json(body))
}
