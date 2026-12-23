//! A private Prometheus registry per service. Route labels come only from the router.
use prometheus::{
    HistogramOpts, HistogramVec, IntCounter, IntCounterVec, IntGauge, Registry, TextEncoder,
};

#[derive(Clone, Debug)]
pub struct Metrics {
    registry: Registry,
    http: IntCounterVec,
    duration: HistogramVec,
    sql: HistogramVec,
    pub(crate) dropped: IntCounter,
    pub(crate) exported: IntCounter,
    pub(crate) failures: IntCounter,
    pub(crate) pending: IntGauge,
}

impl Metrics {
    pub(crate) fn new(service: &str) -> prometheus::Result<Self> {
        let registry =
            Registry::new_custom(None, Some([("service".into(), service.to_owned())].into()))?;
        let labels = &["method", "route", "status_class"];
        let http = IntCounterVec::new(
            prometheus::Opts::new(
                "rustra_http_requests_total",
                "Responses by route and status class.",
            ),
            labels,
        )?;
        let duration = HistogramVec::new(
            HistogramOpts::new(
                "rustra_http_request_duration_seconds",
                "Time until response headers are ready.",
            ),
            &["method", "route"],
        )?;
        let sql = HistogramVec::new(
            HistogramOpts::new("rustra_sql_duration_seconds", "PostgreSQL operation time."),
            &["operation", "outcome"],
        )?;
        let dropped = IntCounter::new(
            "rustra_otlp_spans_dropped_total",
            "Spans lost to saturation, failure or cancellation.",
        )?;
        let exported = IntCounter::new(
            "rustra_otlp_spans_exported_total",
            "Spans in successful OTLP batches.",
        )?;
        let failures = IntCounter::new("rustra_otlp_export_errors_total", "Failed OTLP batches.")?;
        let pending = IntGauge::new("rustra_otlp_pending_spans", "Spans waiting or in flight.")?;
        registry.register(Box::new(http.clone()))?;
        registry.register(Box::new(duration.clone()))?;
        registry.register(Box::new(sql.clone()))?;
        registry.register(Box::new(dropped.clone()))?;
        registry.register(Box::new(exported.clone()))?;
        registry.register(Box::new(failures.clone()))?;
        registry.register(Box::new(pending.clone()))?;
        Ok(Self {
            registry,
            http,
            duration,
            sql,
            dropped,
            exported,
            failures,
            pending,
        })
    }

    pub(crate) fn response(&self, method: &str, route: &str, code: u16, seconds: f64) {
        let class = match code / 100 {
            1 => "1xx",
            2 => "2xx",
            3 => "3xx",
            4 => "4xx",
            5 => "5xx",
            _ => "other",
        };
        self.http.with_label_values(&[method, route, class]).inc();
        self.duration
            .with_label_values(&[method, route])
            .observe(seconds);
    }

    pub(crate) fn query(&self, operation: &str, success: bool, seconds: f64) {
        self.sql
            .with_label_values(&[operation, if success { "ok" } else { "error" }])
            .observe(seconds);
    }

    pub fn dropped(&self) -> u64 {
        self.dropped.get()
    }

    pub fn render(&self) -> prometheus::Result<String> {
        TextEncoder::new().encode_to_string(&self.registry.gather())
    }
}
