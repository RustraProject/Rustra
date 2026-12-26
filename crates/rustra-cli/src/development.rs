//! Generate project-local development files without touching Docker during creation.
use crate::{catalog::Project, plan::Plan};
use std::{fmt::Write, net::TcpListener, path::Path};

fn secret() -> Result<String, String> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Cannot generate local credentials")?;
    let mut value = String::with_capacity(64);
    for byte in bytes {
        write!(value, "{byte:02x}").unwrap();
    }
    Ok(value)
}

pub(crate) fn private_env(template: &str) -> Result<String, String> {
    let mut env = template.to_owned();
    for token in ["@PROJECT@", "@POSTGRES@", "@REDIS@", "@CLIENT@"] {
        if env.contains(token) {
            env = env.replace(token, &secret()?);
        }
    }
    // Hold the listeners together so a single project never receives the same port twice.
    let mut listeners = Vec::new();
    for token in ["@PG_PORT@", "@REDIS_PORT@", "@OIDC_PORT@"] {
        if env.contains(token) {
            let socket = TcpListener::bind(("127.0.0.1", 0))
                .map_err(|_| "Cannot allocate a development port")?;
            let port = socket
                .local_addr()
                .map_err(|_| "Cannot read the allocated development port")?
                .port();
            env = env.replace(token, &port.to_string());
            listeners.push(socket);
        }
    }
    Ok(env)
}

pub fn add(
    plan: &mut Plan,
    project: &Project,
    workspace: &Path,
    auto_start: bool,
    readme: &mut String,
) -> Result<Vec<&'static str>, String> {
    let pg = project.database.is_some();
    let redis = project.cache.is_some();
    let auth = project.auth.is_some();
    let mut services = Vec::new();
    let mut bindings = String::new();
    let mut compose = String::from("services:\n");
    let mut env = String::from(
        "# Local development only. Keep this file private.\n# RUSTRA__SERVER__PORT=8080\n",
    );
    if pg || redis || auth || project.docker {
        env.push_str("COMPOSE_PROJECT_NAME=rustra-@PROJECT@\n");
    }
    if pg || redis || auth {
        writeln!(env, "RUSTRA_DEV_COMPOSE={}", u8::from(auto_start)).unwrap();
    }
    for (enabled, name, key, yaml, settings) in [
        (
            pg,
            "postgres",
            "DATABASE_URL",
            include_str!("../templates/postgres.yaml"),
            r#"
RUSTRA_LOCAL_PG_PORT=@PG_PORT@
RUSTRA_LOCAL_PG_PASSWORD=@POSTGRES@
DATABASE_URL=postgres://postgres:${RUSTRA_LOCAL_PG_PASSWORD}@127.0.0.1:${RUSTRA_LOCAL_PG_PORT}/rustra
"#,
        ),
        (
            redis,
            "redis",
            "REDIS_URL",
            include_str!("../templates/redis.yaml"),
            r#"
RUSTRA_LOCAL_REDIS_PORT=@REDIS_PORT@
RUSTRA_LOCAL_REDIS_PASSWORD=@REDIS@
REDIS_URL=redis://:${RUSTRA_LOCAL_REDIS_PASSWORD}@127.0.0.1:${RUSTRA_LOCAL_REDIS_PORT}/0
"#,
        ),
        (
            auth,
            "keycloak",
            "RUSTRA_OIDC_ISSUER",
            include_str!("../templates/keycloak.yaml"),
            r#"
RUSTRA_LOCAL_OIDC_PORT=@OIDC_PORT@
RUSTRA_LOCAL_SECRET=@CLIENT@
RUSTRA_OIDC_ISSUER=http://127.0.0.1:${RUSTRA_LOCAL_OIDC_PORT}/realms/rustra
RUSTRA_OIDC_AUDIENCE=rustra-api
RUSTRA_TEST_OIDC_LOOPBACK=1
"#,
        ),
    ] {
        if enabled {
            services.push(name);
            writeln!(bindings, "        (\"{name}\", \"{key}\"),").unwrap();
            env.push_str(settings);
            compose.push_str(yaml);
        }
    }
    if pg {
        compose.push_str("volumes:\n  pgdata:\n");
    }
    if auth {
        plan.add(
            "dev/rustra-realm.json",
            include_str!("../templates/rustra-realm.json"),
        );
    }

    if services.is_empty() && project.docker {
        let context = workspace
            .to_str()
            .ok_or("Framework path must be UTF-8")?
            .replace('\\', "/")
            .replace('$', "$$");
        writeln!(compose,"  app:\n    build:\n      context: .\n      additional_contexts:\n        framework: {}\n    ports: [\"127.0.0.1:8080:8080\"]",serde_json::json!(context)).unwrap();
        readme.push_str(
            "\nTo run the application in Docker instead, use `docker compose up --build`.\n",
        );
    }
    if !services.is_empty() || project.docker {
        plan.add("compose.yaml", compose);
    }
    if !services.is_empty() {
        plan.add(
            "src/local.rs",
            include_str!("../templates/local.rs.txt").replace("@SERVICES@", bindings.trim_end()),
        );
        write!(
            readme,
            "\nLocal dependencies: {}. Start Docker before running the service. ",
            services.join(", ")
        )
        .unwrap();
        readme.push_str(if auto_start {
            "A debug run starts these dependencies with Docker Compose and waits for readiness."
        } else {
            "Run `docker compose up -d --wait` before `cargo run`."
        });
        readme.push_str(" Set `RUSTRA_DEV_COMPOSE=0` to manage them yourself. Stop the dependencies with `docker compose down`. Persistent database volumes are retained.\n");
    }
    if auth {
        readme.push_str("\nThe local Keycloak client is `local-check`. Use the client credentials grant with `RUSTRA_LOCAL_SECRET` at the local issuer's `/protocol/openid-connect/token` endpoint. The token grants the rustra.access scope and docs role. Use HTTPS and a separate issuer in production.\n");
    }
    readme.push_str("\nDebug runs and `rustra doctor` read the project .env. Process variables take precedence. Release builds only use process variables. Keep .env private. To recreate it after cloning, copy .env.example to .env and replace any @PLACEHOLDER@ entries with unique random hex values.\n");
    plan.add(
        ".env.example",
        env.replace("@PG_PORT@", "15432")
            .replace("@REDIS_PORT@", "16379")
            .replace("@OIDC_PORT@", "18080")
            .replace("@PROJECT@", "local-@PROJECT@"),
    );
    plan.local_environment(env);
    Ok(services)
}
