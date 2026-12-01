//! Standalone backend (browser UI via Vite or frontend/dist). See also src-tauri/ for the desktop app.

fn main() -> anyhow::Result<()> {
    gitprocess::env::fix_path(); // before any threads exist
    tracing_subscriber::fmt().with_env_filter("info").init();
    tokio::runtime::Runtime::new()?.block_on(async {
        let router = gitprocess::build(gitprocess::Config::from_env()?)?;
        let addr = std::env::var("GITPROCESS_ADDR").unwrap_or_else(|_| "127.0.0.1:7878".into());
        let listener = tokio::net::TcpListener::bind(&addr).await?;
        gitprocess::serve(listener, router).await
    })
}
