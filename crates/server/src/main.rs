use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::RwLock;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt, EnvFilter};
use trophyvault_server::{
    create_app,
    state::{AppState, ServerConfig},
};

fn run_healthcheck() -> Result<(), Box<dyn std::error::Error>> {
    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(5050);
    let addr: SocketAddr = format!("127.0.0.1:{}", port).parse()?;
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(3))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.set_write_timeout(Some(Duration::from_secs(3)))?;
    let req = format!(
        "GET /api/health HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n\r\n",
        port
    );
    stream.write_all(req.as_bytes())?;
    let mut buf = [0u8; 256];
    let n = stream.read(&mut buf)?;
    let status_line = std::str::from_utf8(&buf[..n]).unwrap_or("");
    if status_line.starts_with("HTTP/1.1 200") || status_line.starts_with("HTTP/1.0 200") {
        Ok(())
    } else {
        Err(format!("Unhealthy response: {}", status_line.lines().next().unwrap_or("")).into())
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|a| a == "--healthcheck") {
        if let Err(e) = run_healthcheck() {
            eprintln!("healthcheck failed: {}", e);
            std::process::exit(1);
        }
        return Ok(());
    }

    // 1. Initialize structured logging
    tracing_subscriber::registry()
        .with(
            EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "trophyvault_server=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // 2. Load configuration from environment
    let config = ServerConfig::from_env();
    tracing::info!(
        "Starting TrophyVault Server v{} on port {}",
        env!("CARGO_PKG_VERSION"),
        config.port
    );
    tracing::info!("Database path: {}", config.db_path.display());
    tracing::info!("Static assets directory: {}", config.static_dir.display());

    // 3. Initialize in-memory and persistent state
    let state = Arc::new(RwLock::new(AppState::new(&config)));

    // 4. Construct application router
    let app = create_app(state, config.static_dir);

    // 5. Bind listener and launch Axum server
    let addr = format!("0.0.0.0:{}", config.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    tracing::info!("Server listening on http://{}", addr);

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;
    Ok(())
}
