mod catalog;
mod development;
mod diagnostics;
mod generate;
mod plan;
mod project;
mod schema;

use clap::{Parser, Subcommand};
use rustra_openapi::{Contract, Impact, compare};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::ExitCode,
};

#[derive(Parser)]
#[command(
    name = "rustra",
    version,
    about = "Create, inspect and verify Rustra services"
)]
struct Cli {
    /// Emit one machine-readable JSON document, including on failure.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Create a runnable service using a local Rustra workspace.
    New(project::New),
    /// Add files to the current Rustra project without overwriting edits.
    Generate(generate::Generate),
    /// Show registration, module edges and direct Cargo dependencies.
    Inspect,
    /// List dependency edges from Cargo and module manifests.
    Dependencies,
    /// List registered HTTP endpoints.
    Routes,
    /// Check registration, configuration, dependencies and environment.
    Doctor,
    /// Verify module boundaries.
    #[command(subcommand)]
    Architecture(Architecture),
    /// Export OpenAPI artifacts or compare contracts.
    #[command(subcommand)]
    Api(Api),
}

#[derive(Subcommand)]
enum Architecture {
    /// Check graph integrity, duplicate routes and layer rules.
    Check,
}

#[derive(Subcommand)]
enum Api {
    /// Report breaking or uncertain changes between two contracts.
    Check {
        #[arg(long)]
        baseline: PathBuf,
        #[arg(long)]
        current: PathBuf,
    },
    /// Export the project contract or a supplied spec and its clients.
    Export {
        #[arg(long)]
        input: Option<PathBuf>,
        #[arg(long, default_value = "api")]
        out: PathBuf,
        #[arg(long, alias = "preview")]
        dry_run: bool,
    },
}

fn read(file: &Path) -> Result<Contract, String> {
    let bytes = fs::read(file).map_err(|e| format!("{}: {e}", file.display()))?;
    Contract::parse(&bytes).map_err(|e| format!("{}: {e}", file.display()))
}

fn run(command: Command) -> Result<(u8, Value), String> {
    let root = std::env::current_dir().map_err(|e| e.to_string())?;
    let result = match command {
        Command::Api(Api::Check { baseline, current }) => {
            let differences = compare(&read(&baseline)?, &read(&current)?);
            let code = if differences.is_empty() {
                0
            } else if differences.iter().any(|d| d.impact == Impact::Breaking) {
                1
            } else {
                2
            };
            let changes=differences.iter().map(|d|json!({"impact":format!("{:?}",d.impact),"location":d.location,"reason":d.reason})).collect::<Vec<_>>();
            return Ok((
                code,
                json!({"status":(["Compatible","Breaking","Review"][code as usize]),"changes":changes}),
            ));
        }
        Command::Api(Api::Export {
            input,
            out,
            dry_run,
        }) => {
            let contract = match input {
                Some(file) => read(&file)?,
                None => Contract::parse(
                    catalog::Catalog::load(&root)?
                        .spec()?
                        .to_string()
                        .as_bytes(),
                )?,
            };
            let mut plan = plan::Plan::default();
            for (file, text) in contract.artifacts()? {
                plan.add(file, text);
            }
            plan.apply(&root.join(out), dry_run)?
        }
        Command::New(options) => project::create(&root, options)?,
        Command::Generate(options) => generate::generate(&root, options)?,
        cmd => return diagnostics::report(&root, cmd),
    };
    Ok((0, result))
}

fn main() -> ExitCode {
    let json = std::env::args_os().any(|arg| arg == "--json");
    let (code, value) = match Cli::try_parse() {
        Ok(cli) => match run(cli.command) {
            Ok(result) => result,
            Err(error) => (2, json!({"error":error})),
        },
        Err(e) if !e.use_stderr() => {
            if json {
                println!("{}", json!({"help":e.to_string()}));
            } else {
                print!("{e}");
            }
            return ExitCode::SUCCESS;
        }
        Err(e) => (2, json!({"error":e.to_string()})),
    };
    if json {
        println!("{value}");
    } else if let Some(error) = value["error"].as_str() {
        eprintln!("{error}");
    } else if let Some(changes) = value["changes"].as_array() {
        if changes.is_empty() {
            println!("Compatible");
        }
        for change in changes {
            println!(
                "{} {} {}",
                change["impact"].as_str().unwrap(),
                change["location"].as_str().unwrap(),
                change["reason"].as_str().unwrap()
            );
        }
    } else {
        println!("{value:#}");
    }
    ExitCode::from(code)
}
