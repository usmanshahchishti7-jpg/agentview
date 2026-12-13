use clap::{Parser, Subcommand};
use ignore::WalkBuilder;
use serde_json::{json, Value};
use std::io::Read;
use std::path::PathBuf;
use std::process::Command;

#[derive(Parser)]
#[command(
    name = "agentview",
    version,
    about = "Short, clean project summaries for AI agents"
)]
struct Cli {
    /// Limit output to about this many tokens (1 token is about 4 characters)
    #[arg(long, global = true)]
    budget: Option<usize>,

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
    /// Summarize git changes since the last commit
    Diff {
        /// Print JSON instead of text
        #[arg(long)]
        json: bool,
    },
    /// Show only the error lines of a command's output
    Errors {
        /// Command to run, for example: agentview errors cargo build
        /// (if empty, reads text piped in)
        #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
        cmd: Vec<String>,
    },
}

fn main() {
    let cli = Cli::parse();
    let budget = cli.budget;
    match cli.command {
        Commands::Tree { path, depth, json } => run_tree(&path, depth, json, budget),
        Commands::Diff { json } => run_diff(json, budget),
        Commands::Errors { cmd } => run_errors(cmd, budget),
    }
}

// ---------- helpers ----------

fn human_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// Print text, but stop when the token budget is used up.
fn print_text(text: &str, budget: Option<usize>) {
    let b = match budget {
        Some(b) => b,
        None => {
            print!("{}", text);
            return;
        }
    };
    let limit = b * 4; // about 4 characters per token
    let total = text.lines().count();
    let mut used = 0;
    let mut shown = 0;
    for line in text.lines() {
        let cost = line.chars().count() + 1;
        if used + cost > limit {
            break;
        }
        println!("{}", line);
        used += cost;
        shown += 1;
    }
    if shown < total {
        println!("... {} more lines hidden (budget: {} tokens)", total - shown, b);
    }
}

/// Keep only as many JSON entries as the budget allows.
/// Returns true if some entries were cut.
fn fit_json(entries: &mut Vec<Value>, budget: Option<usize>) -> bool {
    let b = match budget {
        Some(b) => b,
        None => return false,
    };
    let limit = b * 4;
    let mut used = 0;
    let mut keep = 0;
    for e in entries.iter() {
        let cost = e.to_string().chars().count() + 1;
        if used + cost > limit {
            break;
        }
        used += cost;
        keep += 1;
    }
    let truncated = keep < entries.len();
    entries.truncate(keep);
    truncated
}

/// Run a git command and return its output, or None if it failed.
fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&out.stdout).to_string())
}

// ---------- tree ----------

fn run_tree(root: &PathBuf, depth: usize, as_json: bool, budget: Option<usize>) {
    let mut json_entries: Vec<Value> = Vec::new();
    let mut text = String::new();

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
                text.push_str(&format!("{}{}/\n", indent, name));
            } else {
                text.push_str(&format!("{}{} ({})\n", indent, name, human_size(size)));
            }
        }
    }

    if as_json {
        let truncated = fit_json(&mut json_entries, budget);
        println!("{}", json!({ "entries": json_entries, "truncated": truncated }));
    } else {
        print_text(&text, budget);
    }
}

// ---------- diff ----------

fn run_diff(as_json: bool, budget: Option<usize>) {
    let numstat = match git(&["diff", "HEAD", "--numstat"]) {
        Some(s) => s,
        None => {
            eprintln!("agentview: not a git repository, or it has no commits yet");
            std::process::exit(1);
        }
    };
    let untracked = git(&["ls-files", "--others", "--exclude-standard"]).unwrap_or_default();

    let mut files: Vec<(String, u64, u64)> = Vec::new();
    let mut total_added = 0;
    let mut total_removed = 0;

    for line in numstat.lines() {
        let parts: Vec<&str> = line.split('\t').collect();
        if parts.len() < 3 {
            continue;
        }
        // binary files show "-", so we count them as 0
        let added = parts[0].parse::<u64>().unwrap_or(0);
        let removed = parts[1].parse::<u64>().unwrap_or(0);
        total_added += added;
        total_removed += removed;
        files.push((parts[2].to_string(), added, removed));
    }

    let new_files: Vec<String> = untracked.lines().map(|l| l.to_string()).collect();

    if as_json {
        let mut entries: Vec<Value> = files
            .iter()
            .map(|(p, a, r)| json!({ "path": p, "added": a, "removed": r }))
            .collect();
        let truncated = fit_json(&mut entries, budget);
        println!(
            "{}",
            json!({
                "files_changed": files.len(),
                "added": total_added,
                "removed": total_removed,
                "files": entries,
                "untracked": new_files,
                "truncated": truncated,
            })
        );
        return;
    }

    let mut text = String::new();
    if files.is_empty() && new_files.is_empty() {
        text.push_str("no changes\n");
    }
    if !files.is_empty() {
        text.push_str(&format!(
            "{} files changed, +{} -{}\n",
            files.len(),
            total_added,
            total_removed
        ));
        for (path, added, removed) in &files {
            text.push_str(&format!("  +{} -{} {}\n", added, removed, path));
        }
    }
    if !new_files.is_empty() {
        text.push_str(&format!("untracked ({}):\n", new_files.len()));
        for f in &new_files {
            text.push_str(&format!("  {}\n", f));
        }
    }
    print_text(&text, budget);
}

// ---------- errors ----------

fn run_errors(cmd: Vec<String>, budget: Option<usize>) {
    let output = if cmd.is_empty() {
        let mut bytes = Vec::new();
        std::io::stdin().read_to_end(&mut bytes).ok();
        String::from_utf8_lossy(&bytes).to_string()
    } else {
        match Command::new(&cmd[0]).args(&cmd[1..]).output() {
            Ok(o) => format!(
                "{}\n{}",
                String::from_utf8_lossy(&o.stdout),
                String::from_utf8_lossy(&o.stderr)
            ),
            Err(e) => {
                eprintln!("agentview: could not run '{}': {}", cmd[0], e);
                std::process::exit(1);
            }
        }
    };

    let total = output.lines().count();
    let mut kept: Vec<String> = Vec::new();
    let mut after_error = false;

    for line in output.lines() {
        let t = line.trim();
        let lower = t.to_lowercase();

        // lines that mention "error" in a crate name or hint, not a real error
        let is_noise = [
            "compiling",
            "downloading",
            "downloaded",
            "checking",
            "fresh",
            "locking",
            "adding",
            "updating",
            "for more information",
        ]
        .iter()
        .any(|p| lower.starts_with(p));

        let is_error = !is_noise
            && (lower.contains("error") || lower.contains("failed") || lower.contains("panicked"));

        if is_error {
            kept.push(t.to_string());
            after_error = true;
        } else if after_error && t.starts_with("-->") {
            // the file and line number that belongs to the error above
            kept.push(t.to_string());
            after_error = false;
        } else {
            after_error = false;
        }
    }

    let mut text = String::new();
    if kept.is_empty() {
        text.push_str(&format!("no errors found ({} lines checked)\n", total));
    } else {
        text.push_str(&format!(
            "{} error lines (from {} total lines):\n",
            kept.len(),
            total
        ));
        for k in &kept {
            text.push_str(&format!("{}\n", k));
        }
    }
    print_text(&text, budget);
}