//! mimaguanli 服务端入口。
//!
//! 业务逻辑都在 `pm-server` 库里（`lib.rs`），这里只负责：
//! 读配置、初始化日志、开库、监听端口。

use std::net::SocketAddr;

use pm_server::{build_router, db, AppState, Config};
use tokio::net::TcpListener;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Docker HEALTHCHECK 调用：`pm-server healthcheck`
    if std::env::args().nth(1).as_deref() == Some("healthcheck") {
        return run_healthcheck();
    }

    let cfg = Config::from_env();
    init_tracing(&cfg);

    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        data_dir = %cfg.data_dir,
        "mimaguanli 服务端启动中"
    );

    if let Some(dir) = &cfg.web_dir {
        tracing::info!(dir = %dir, "已启用 Web 静态文件托管");
    }

    let db = db::Db::open(&cfg)?;
    let state = AppState::new(db, cfg.clone());
    let app = build_router(state);

    let listener = TcpListener::bind(&cfg.listen_addr).await?;
    tracing::info!(addr = %cfg.listen_addr, "开始接受请求");

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}

fn init_tracing(cfg: &Config) {
    let filter = EnvFilter::try_new(&cfg.log_level).unwrap_or_else(|_| EnvFilter::new("info"));
    let registry = tracing_subscriber::registry().with(filter);

    if cfg.log_format.eq_ignore_ascii_case("json") {
        registry
            .with(tracing_subscriber::fmt::layer().json())
            .init();
    } else {
        registry.with(tracing_subscriber::fmt::layer()).init();
    }
}

/// 极轻的健康检查：只验证端口能连上。
///
/// 不在这里发 HTTP 请求，是为了不把 HTTP 客户端塞进服务端二进制里。
fn run_healthcheck() -> Result<(), Box<dyn std::error::Error>> {
    use std::net::TcpStream;
    use std::time::Duration;

    let listen = std::env::var("PM_LISTEN_ADDR").unwrap_or_else(|_| "0.0.0.0:8080".to_string());

    // 0.0.0.0 / [::] 不能直接连，换成回环地址
    let target = if let Some(rest) = listen.strip_prefix("0.0.0.0:") {
        format!("127.0.0.1:{rest}")
    } else if let Some(rest) = listen.strip_prefix("[::]:") {
        format!("127.0.0.1:{rest}")
    } else {
        listen.clone()
    };

    let addr: SocketAddr = target
        .parse()
        .map_err(|_| format!("PM_LISTEN_ADDR 不是合法地址：{listen}"))?;

    match TcpStream::connect_timeout(&addr, Duration::from_secs(2)) {
        Ok(_) => {
            println!("ok");
            Ok(())
        }
        Err(e) => {
            eprintln!("健康检查失败：{addr} 不可连接（{e}）");
            std::process::exit(1);
        }
    }
}
