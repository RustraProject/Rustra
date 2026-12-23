use framework::{
    observability::{Telemetry, health::Health},
    prelude::*,
};

fn main() -> Result<(), framework::observability::Error> {
    let telemetry = Telemetry::new("probe-only", None)?;
    let probes = Health::new(framework::context::Context::default());
    let router = App::new().route("/", get(|| async { "ok" })).into_router();
    let _router = telemetry.instrument(router.merge(probes.routes()));
    Ok(())
}
