use anyhow::Context;
use clap::Parser;
use rmcp::{ServiceExt, transport::stdio};
use tpmcp::server::{ToolSet, Tpmcp};
use tpmcp::tools::OnStale;
use tpmcp::version::VERSION;

/// Python and Jupyter notebook MCP server.
#[derive(Parser)]
#[command(name = "tpmcp", version = VERSION, about)]
struct Cli {
    /// Also expose generic Python/text file tools (py_read, py_write,
    /// py_edit, file_copy, file_move, file_delete). Off by default: coding
    /// hosts (opencode, Claude Code, VS Code, Cursor) already provide native
    /// file tools.
    #[arg(long)]
    file_tools: bool,
    /// Refuse a cell_edit whose revision is stale instead of rebasing it
    /// onto the current file when the cell is addressed by id/name and the
    /// anchor still matches. Default: rebase. Hidden compatibility/audit
    /// switch; TPMCP_ON_STALE=conflict sets the same mode.
    #[arg(long, value_enum, hide = true)]
    on_stale: Option<OnStale>,
}

// Single-threaded runtime: the stdio pump and tool routing share one worker,
// while tool bodies run on the blocking pool (tools::blocking), so long
// lint/format passes and cross-process lock waits never stall the
// connection. Also drops the ~12 idle multi-thread workers from the
// footprint.
#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    // The stdio transport owns stdout, so all logging must go to stderr.
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
        )
        .init();

    let tools = if cli.file_tools {
        ToolSet::NotebookAndFiles
    } else {
        ToolSet::Notebook
    };
    let on_stale = OnStale::resolve(cli.on_stale).map_err(anyhow::Error::msg)?;
    let service = Tpmcp::with_on_stale(tools, on_stale)
        .serve(stdio())
        .await
        .context("failed to start MCP server on stdio")?;
    service.waiting().await.context("MCP server stopped")?;
    Ok(())
}
