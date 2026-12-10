use clap::{Parser, Subcommand};
use ignore::WalkBuilder;
use serde_json::json;
use std::path::PathBuf;

#[derive(Parser)]
#[command(
    name = "agentview",
    version,
    about = "Short, clean project summaries for AI agents"
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Subcommand)]
enum Commands {
    /// Show a compact file tree
    Tree {
        /// Folder to show (default: current folder)
        #[arg(default_value = ".")]
        path: PathBuf,

        /// How many folder levels to show
        #[arg(long, default_value_t = 3)]
        depth: usize,

        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    match cli.command {
        Commands::Tree { path, depth, json } => run_tree(&path, depth, json),
    }
}

fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

fn run_tree(root: &PathBuf, depth: usize, as_json: bool) {
    let mut json_entries = Vec::new();

    let walker = WalkBuilder::new(root)
        .max_depth(Some(depth))
        .sort_by_file_path(|a, b| a.cmp(b))
        .build();

    for result in walker {
        let entry = match result {
            Ok(e) => e,
            Err(_) => continue,
        };

        // depth 0 is the root folder itself, skip it
        if entry.depth() == 0 {
            continue;
        }

        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let size = if is_dir {
            0
        } else {
            entry.metadata().map(|m| m.len()).unwrap_or(0)
        };
        let name = entry.file_name().to_string_lossy().to_string();

        if as_json {
            let rel = entry
                .path()
                .strip_prefix(root)
                .unwrap_or(entry.path())
                .to_string_lossy()
                .replace('\\', "/");
            json_entries.push(json!({
                "path": rel,
                "type": if is_dir { "dir" } else { "file" },
                "size": size,
            }));
        } else {
            let indent = "  ".repeat(entry.depth() - 1);
            if is_dir {
                println!("{}{}/", indent, name);
            } else {
                println!("{}{} ({})", indent, name, human_size(size));
            }
        }
    }

    if as_json {
        let out = json!({ "entries": json_entries });
        println!("{}", out);
    }
}