use crate::{
    catalog::{Project, identifier},
    generate,
    plan::Plan,
};
use clap::{Args, ValueEnum};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Template {
    Minimal,
    Enterprise,
    Modular,
}

#[derive(Args)]
pub struct New {
    /// Directory to create. Use --name for a non-ASCII directory name.
    directory: PathBuf,
    #[arg(long)]
    name: Option<String>,
    #[arg(long, value_enum, default_value = "minimal")]
    template: Template,
    /// Workspace containing crates/rustra.
    #[arg(long)]
    framework: Option<PathBuf>,
    #[arg(long,value_parser=["postgres"])]
    database: Option<String>,
    /// Cache generated resource lists in Redis using REDIS_URL.
    #[arg(long,value_parser=["redis"])]
    cache: Option<String>,
    /// Require verified access tokens from a configured OIDC issuer.
    #[arg(long,value_parser=["oidc"])]
    auth: Option<String>,
    /// Serve the registered contract at /openapi.json.
    #[arg(long)]
    openapi: bool,
    /// Add a BuildKit recipe with a local framework context.
    #[arg(long)]
    docker: bool,
    /// Generate Compose files but do not start services on a debug run.
    #[arg(long)]
    no_auto_start: bool,
    /// Show all planned files without writing.
    #[arg(long, alias = "preview")]
    dry_run: bool,
}

fn manifest(project: &Project, path: &str) -> String {
    let mut features = vec!["web"];
    if project.cache.is_some() {
        features.push("redis");
    }
    if project.auth.is_some() {
        features.push("security")
    }
    if project.openapi {
        features.push("openapi")
    }
    let db = if project.database.is_some() {
        features.push("orm");
        "sqlx = { version = \"0.8.6\", default-features = false, features = [\"runtime-tokio\", \"tls-rustls-ring-webpki\", \"postgres\", \"migrate\", \"macros\"] }\n"
    } else {
        ""
    };
    include_str!("../templates/Cargo.toml.txt")
        .replace("@NAME@", &project.name)
        .replace("@DATABASE@", db)
        .replace("@FEATURES@", &json!(features).to_string())
        .replace("@PATH@", &json!(path).to_string())
}

pub fn crate_name(name: &str) -> Result<String, String> {
    let code = name.replace('-', "_");
    if !identifier(&code)
        || matches!(
            code.as_str(),
            "rustra"
                | "tokio"
                | "axum"
                | "sqlx"
                | "serde"
                | "serde_json"
                | "std"
                | "core"
                | "test"
                | "build"
                | "deps"
                | "examples"
                | "incremental"
                | "con"
                | "aux"
                | "nul"
                | "prn"
        )
    {
        return Err("Choose a lowercase Cargo package name with --name".into());
    }
    Ok(code)
}

pub fn create(base: &Path, options: New) -> Result<Value, String> {
    let root = base.join(options.directory);
    let name = options
        .name
        .or_else(|| root.file_name()?.to_str().map(String::from))
        .ok_or("Missing project name")?;
    let code = crate_name(&name)?;
    if root.exists()
        && !root.join("rustra.json").is_file()
        && fs::read_dir(&root)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
    {
        return Err("Refusing to initialize a nonempty directory".into());
    }
    let workspace = options.framework.map(|p| base.join(p)).unwrap_or_else(|| {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .into()
    });
    let facade = workspace.join("crates/rustra");
    if !facade.join("Cargo.toml").is_file() {
        return Err("Use --framework to select a local Rustra workspace".into());
    }
    let path = facade
        .to_str()
        .ok_or("Framework path must be UTF-8")?
        .replace('\\', "/");
    let pg = options.database.is_some();
    let mut required_env = Vec::new();
    if options.cache.is_some() {
        required_env.push("REDIS_URL".to_string());
    }
    if pg {
        required_env.push("DATABASE_URL".to_string());
    }
    if options.auth.is_some() {
        required_env.extend([
            "RUSTRA_OIDC_ISSUER".to_string(),
            "RUSTRA_OIDC_AUDIENCE".to_string(),
        ]);
    }
    let project = Project {
        name: name.clone(),
        template: options
            .template
            .to_possible_value()
            .unwrap()
            .get_name()
            .into(),
        openapi: options.openapi
            || (options.template == Template::Enterprise && options.auth.is_some()),
        docker: options.docker,
        database: options.database,
        cache: options.cache,
        auth: options.auth,
        required_env,
    };
    let mut plan = Plan::default();
    plan.add("rustra.json", format!("{:#}\n", json!(&project)));
    plan.add("Cargo.toml", manifest(&project, &path));
    plan.add("catalog.rs", include_str!("catalog.rs"));
    plan.add("build.rs", include_str!("../templates/build.rs"));
    plan.add(".gitignore", "/target/\n.env\n");
    plan.add(
        "application.toml",
        "[server]\nhost = \"127.0.0.1\"\nport = 8080\nshutdown_ms = 30000\n",
    );
    let mut lib = String::from("include!(concat!(env!(\"OUT_DIR\"), \"/registry.rs\"));\n");
    if project.openapi {
        lib.push_str(
            r#"
async fn openapi() -> axum::Json<serde_json::Value> {
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/openapi.json"));
    static SPEC: std::sync::OnceLock<rustra::openapi::Contract> = std::sync::OnceLock::new();
    let spec = SPEC.get_or_init(|| rustra::openapi::Contract::parse(bytes).expect("registered API"));
    axum::Json(spec.value().clone())
}
"#,
        );
    }
    plan.add("src/lib.rs", lib);
    let state = if pg {
        plan.add("migrations/.gitkeep", "");
        r#"let database = rustra::postgres::Database::connect(env.require("DATABASE_URL")?, Default::default()).await?;
    if std::env::args().any(|arg| arg == "--migrate") {
        database.migrate(&sqlx::migrate!()).await?;
        return Ok(());
    }
    let state: AppState = database.pool().clone();"#
    } else {
        "let state = AppState::default();"
    };
    let mut main = include_str!("../templates/main.rs.txt").replace("@CRATE@", &code);
    let local = pg || project.cache.is_some() || project.auth.is_some();
    main = main
        .replace(
            "@LOCAL_MODULE@",
            if local {
                "#[cfg(debug_assertions)]\nmod local;\n"
            } else {
                ""
            },
        )
        .replace(
            "@LOCAL_START@",
            if local {
                "#[cfg(debug_assertions)]\n    local::start(&env)?;"
            } else {
                ""
            },
        );
    if project.auth.is_some() {
        main = main
            .replace("application(state)", "application(state, authority)?")
            .replace(
                "@STATE@",
                &format!(
                    "{state}\n    {}",
                    include_str!("../templates/authority.rs.txt")
                ),
            );
    }
    main = main.replace("@STATE@", state);
    if project.cache.is_some() {
        let namespace = if pg {
            format!("{name:?}")
        } else {
            format!(
                r#"&format!("{name}-{{}}-{{}}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis())"#
            )
        };
        let init = format!(
            r#"let cache = rustra::cache::Cache::redis({namespace}, env.require("REDIS_URL")?, rustra::cache::Outage::Bypass)?;
    let listener ="#
        );
        main = main
            .replace("let listener =", &init)
            .replace("application(state", "application(state, cache");
    }
    plan.add("src/main.rs", main);
    generate::test(&mut plan, &project, "smoke")?;
    generate::module(&mut plan, "hello", "domain", &[]);
    generate::controller(&mut plan, "hello", "/hello", "Hello from Rustra");
    let mut readme = format!(
        "# {name}\n\nRun cargo test and cargo run. Visit GET /hello. Use cargo run -- --ephemeral for an OS-assigned port.\n"
    );
    if options.template == Template::Modular {
        generate::module(&mut plan, "welcome", "feature", &["hello"]);
        generate::controller(&mut plan, "welcome", "/welcome", "Welcome");
        readme.push_str(
            "\nThe welcome feature depends on hello. Check the graph with rustra dependencies.\n",
        );
    }
    if options.template == Template::Enterprise {
        generate::module(&mut plan, "health", "adapter", &["hello"]);
        generate::controller(&mut plan, "health", "/health/live", "live");
        generate::module(&mut plan, "ready", "adapter", &["hello"]);
        if pg {
            generate::database_readiness(&mut plan);
        } else {
            generate::controller(&mut plan, "ready", "/health/ready", "ready");
        }
        readme.push_str("\nProbe /health/live and /health/ready. Configuration is read from application.toml and RUSTRA__SERVER__* overrides.\n");
    }
    if pg {
        readme.push_str("\nSet DATABASE_URL for PostgreSQL. Review migrations and explicitly run cargo run -- --migrate before using database resources. Normal startup does not migrate.\n");
    }
    if project.openapi {
        readme.push_str("\nGET /openapi.json serves the API contract. Run rustra api export to create clients.\n");
    }
    if project.auth.is_some() {
        readme.push_str("\nSet RUSTRA_OIDC_ISSUER to the HTTPS issuer URL and RUSTRA_OIDC_AUDIENCE to the API client ID. Requests need an RS256 bearer access token with the rustra.access scope. Writes also need the writer role. The OpenAPI route needs the docs role. Keep tenant filtering in application data access.\n");
    }
    if project.cache.is_some() {
        readme.push_str("\nSet REDIS_URL. Generated resource lists use a 30-second Redis cache. Reads bypass an unavailable cache. Successful writes invalidate the list after persistence. Keep a separate namespace for each dataset.\n");
    }
    if project.docker {
        plan.add(
            "Cargo.container.toml",
            manifest(&project, "../framework/crates/rustra"),
        );
        plan.add(
            "Dockerfile",
            include_str!("../templates/Dockerfile").replace("@NAME@", &name),
        );
        plan.add(".dockerignore", "target\n.git\n.env*\napi\n");
        readme.push_str("\nBuild with docker buildx build --build-context framework=/path/to/Rustra --load -t service .\n");
    }
    let services = crate::development::add(
        &mut plan,
        &project,
        &workspace,
        !options.no_auto_start,
        &mut readme,
    )?;
    plan.add("README.md", readme);
    let mut result = plan.apply(&root, options.dry_run)?;
    result["development"] =
        json!({"services":services,"auto_start":local && !options.no_auto_start});
    Ok(result)
}
