mod headless;
mod http;
mod service_models;
mod stdio_mcp;
use axum::{Json, Router, routing::get};
use serde_json::{Value, json};
use tokio::net::TcpListener;

async fn health() -> Json<Value> {
    Json(json!({
        "app": "nexmind",
        "version": env!("CARGO_PKG_VERSION"),
        "pid": std::process::id(),
        "static": false,
        "capabilities": {}
    }))
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("mcp")) {
        return stdio_mcp::serve().await;
    }
    let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
    let addr = listener.local_addr()?;
    let port = std::env::var("NEXMIND_WEBHOOK_PORT")
        .ok()
        .map(|p| p.parse::<u16>())
        .transpose()?
        .unwrap_or(8800);
    let receiver = match TcpListener::bind(("127.0.0.1", port)).await {
        Ok(listener) => Some(listener),
        Err(e) => {
            eprintln!("Webhook 接收器启动失败: {e}");
            None
        }
    };
    let receiver_port = receiver
        .as_ref()
        .map(TcpListener::local_addr)
        .transpose()?
        .map(|a| a.port());
    let store = nexmind::Workspace::local()?;
    if let Some(path) = store.search_path() {
        let engines = service_models::Engines::default();
        tokio::spawn(nexmind::Workspace::memory_clock(path, move |saved| {
            engines.provider(saved).ok().map(|p| (*p).clone())
        }));
    }
    let (routes, ingress) = http::service_routes(store, addr.port(), receiver_port);
    if let Some(receiver) = receiver {
        tokio::spawn(async move {
            if let Err(e) = axum::serve(receiver, ingress).await {
                eprintln!("Webhook 接收器已停止: {e}")
            }
        });
    }
    println!("http://{addr}");
    axum::serve(
        listener,
        Router::new()
            .route("/api/health", get(health))
            .merge(routes),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn health_identifies_current_native_process() {
        let Json(status) = health().await;
        assert_eq!(status["pid"], std::process::id());
        assert_eq!(status["app"], "nexmind");
        assert_eq!(status["static"], false);
        assert_eq!(status["capabilities"], json!({}));
    }
}
