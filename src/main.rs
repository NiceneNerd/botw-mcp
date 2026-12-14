mod config;
mod doc;
mod expr;
mod render;
mod resolve;
mod sarc;
mod sniff;
mod tools;

use std::path::PathBuf;

use anyhow::Result;
use botw_utils::hashes::Platform;
use clap::{Parser, ValueEnum};
use rmcp::ServiceExt;

use crate::config::Config;

/// MCP server for inspecting and editing Breath of the Wild data files.
#[derive(Parser, Debug)]
#[command(version, about)]
struct Args {
    /// Base game dump root (the folder holding `content/`, or `content/` itself).
    #[arg(long, value_name = "DIR")]
    base: Vec<PathBuf>,

    /// Update dump root, searched before base.
    #[arg(long, value_name = "DIR")]
    update: Vec<PathBuf>,

    /// DLC dump root, searched before base.
    #[arg(long, value_name = "DIR")]
    dlc: Vec<PathBuf>,

    /// Which stock hash table to compare against by default.
    #[arg(long, value_enum, default_value_t = StockPlatform::Switch)]
    platform: StockPlatform,

    /// Refuse every write.
    #[arg(long)]
    read_only: bool,

    /// Default item limit for list tools.
    #[arg(long, default_value_t = 100)]
    max_items: usize,

    /// Default byte budget for inline binary previews.
    #[arg(long, default_value_t = 4096)]
    max_value_bytes: usize,
}

#[derive(Clone, Copy, Debug, ValueEnum)]
enum StockPlatform {
    /// Switch, which is also the table to use for a mixed dump.
    Switch,
    /// Wii U.
    Wiiu,
}

impl From<StockPlatform> for Platform {
    fn from(platform: StockPlatform) -> Platform {
        match platform {
            StockPlatform::Switch => Platform::Switch,
            StockPlatform::Wiiu => Platform::WiiU,
        }
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let config = Config::new(
        args.base,
        args.update,
        args.dlc,
        args.platform.into(),
        args.read_only,
        args.max_items,
        args.max_value_bytes,
    );
    let server = tools::Botw::new(config);
    let running = server.serve(rmcp::transport::stdio()).await?;
    running.waiting().await?;
    Ok(())
}
