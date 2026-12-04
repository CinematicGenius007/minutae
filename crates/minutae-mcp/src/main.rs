use minutae_mcp::MeetingServer;
use rmcp::ServiceExt;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = match args.next() {
        None => minutae_core::paths::database_file(),
        Some(arg) if arg == "--db" => args
            .next()
            .map(std::path::PathBuf::from)
            .ok_or_else(|| anyhow::anyhow!("--db requires a path"))?,
        _ => anyhow::bail!("usage: minutae-mcp [--db <path>]"),
    };
    anyhow::ensure!(args.next().is_none(), "usage: minutae-mcp [--db <path>]");
    let server = MeetingServer::open(path)?;
    server
        .serve(rmcp::transport::stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
