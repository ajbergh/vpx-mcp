mod backend;
mod native;
mod catalog;
mod assets;
mod references;
mod script_analysis;
mod server;
mod workspace;

use anyhow::Result;
use rmcp::{ServiceExt, transport::stdio};
use server::VpxServer;

#[tokio::main]
async fn main() -> Result<()> {
    // stdout is exclusively MCP transport. Never inherit CLI stdout or stderr.
    let server = VpxServer::from_env()?;
    let service = server.serve(stdio()).await?;
    service.waiting().await?;
    Ok(())
}
