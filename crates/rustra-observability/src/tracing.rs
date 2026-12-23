//! Request-local W3C trace context, outbound HTTP and explicit PostgreSQL spans.
use crate::Telemetry;
use axum::{
    Router,
    extract::{MatchedPath, Request, State},
    http::{HeaderMap, Method},
    middleware::{Next, from_fn_with_state},
    response::Response,
};
use opentelemetry::{
    Context, KeyValue,
    context::FutureExt,
    propagation::TextMapPropagator,
    trace::{SpanKind, Status, TraceContextExt, Tracer},
};
use opentelemetry_http::{HeaderExtractor, HeaderInjector};
use opentelemetry_sdk::propagation::TraceContextPropagator;
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct Correlation {
    pub trace_id: String,
    pub request_id: String,
}

/// Read the current request identifiers while polling an instrumented handler.
pub fn current() -> Option<Correlation> {
    Context::current().get::<Correlation>().cloned()
}

/// Propagate to an outgoing HTTP request without copying credentials or baggage.
pub fn inject(headers: &mut HeaderMap) {
    headers.remove("traceparent");
    headers.remove("tracestate");
    TraceContextPropagator::new().inject_context(&Context::current(), &mut HeaderInjector(headers));
}

#[derive(Clone, Copy, Debug)]
pub enum Operation {
    Select,
    Insert,
    Update,
    Delete,
    Transaction,
    Other,
}
impl Operation {
    fn name(self) -> &'static str {
        match self {
            Self::Select => "SELECT",
            Self::Insert => "INSERT",
            Self::Update => "UPDATE",
            Self::Delete => "DELETE",
            Self::Transaction => "TRANSACTION",
            Self::Other => "OTHER",
        }
    }
}

impl Telemetry {
    /// Apply to a complete router outside the error and access control layers.
    pub fn instrument(&self, router: Router) -> Router {
        router.layer(from_fn_with_state(self.clone(), server))
    }
    /// Observe the future without examining SQL text, bound values, errors or rows.
    pub async fn sql<T, E>(
        &self,
        op: Operation,
        query: impl Future<Output = Result<T, E>>,
    ) -> Result<T, E> {
        let name = op.name();
        let start = Instant::now();
        let span = self
            .0
            .tracer
            .span_builder(format!("postgresql {name}"))
            .with_kind(SpanKind::Client)
            .with_attributes([
                KeyValue::new("db.system.name", "postgresql"),
                KeyValue::new("db.operation.name", name),
            ])
            .start(&self.0.tracer);
        let cx = Context::current_with_span(span);
        let result = query.with_context(cx.clone()).await;
        if result.is_err() {
            cx.span()
                .set_status(Status::error("database operation failed"));
        }
        cx.span().end();
        self.metrics()
            .query(name, result.is_ok(), start.elapsed().as_secs_f64());
        result
    }

    /// Issue a trusted outbound request with a client span and W3C propagation.
    pub async fn send(
        &self,
        builder: reqwest::RequestBuilder,
    ) -> Result<reqwest::Response, reqwest::Error> {
        let (client, request) = builder.build_split();
        let mut req = request?;
        let verb = method(req.method()).to_owned();
        let span = self
            .0
            .tracer
            .span_builder(format!("HTTP {verb}"))
            .with_kind(SpanKind::Client)
            .with_attributes([KeyValue::new("http.request.method", verb)])
            .start(&self.0.tracer);
        let cx = Context::current_with_span(span);
        let result = async {
            inject(req.headers_mut());
            client.execute(req).await
        }
        .with_context(cx.clone())
        .await;
        match &result {
            Ok(res) => {
                cx.span().set_attribute(KeyValue::new(
                    "http.response.status_code",
                    i64::from(res.status().as_u16()),
                ));
                if res.status().is_client_error() || res.status().is_server_error() {
                    cx.span().set_status(Status::error("downstream error"));
                }
            }
            Err(_) => cx.span().set_status(Status::error("transport error")),
        }
        cx.span().end();
        result
    }
}

fn method(method: &Method) -> &'static str {
    match *method {
        Method::GET => "GET",
        Method::HEAD => "HEAD",
        Method::POST => "POST",
        Method::PUT => "PUT",
        Method::DELETE => "DELETE",
        Method::PATCH => "PATCH",
        Method::OPTIONS => "OPTIONS",
        Method::CONNECT => "CONNECT",
        Method::TRACE => "TRACE",
        _ => "OTHER",
    }
}

async fn server(State(obs): State<Telemetry>, mut req: Request, next: Next) -> Response {
    let start = Instant::now();
    let route = req
        .extensions()
        .get::<MatchedPath>()
        .map(|v| v.as_str())
        .unwrap_or("unmatched")
        .to_owned();
    let verb = method(req.method());
    let parent = if req.headers().get_all("traceparent").iter().count() == 1 {
        TraceContextPropagator::new()
            .extract_with_context(&Context::new(), &HeaderExtractor(req.headers()))
    } else {
        Context::new()
    };
    let span = obs
        .0
        .tracer
        .span_builder(format!("{verb} {route}"))
        .with_kind(SpanKind::Server)
        .with_attributes([
            KeyValue::new("http.request.method", verb),
            KeyValue::new("http.route", route.clone()),
        ])
        .start_with_context(&obs.0.tracer, &parent);
    let cx = parent.with_span(span);
    let trace_id = cx.span().span_context().trace_id().to_string();
    let request_id = cx.span().span_context().span_id().to_string();
    let correlation = Correlation {
        trace_id: trace_id.clone(),
        request_id: request_id.clone(),
    };
    req.extensions_mut()
        .insert(rustra_error::TraceId(trace_id.clone()));
    req.extensions_mut().insert(correlation.clone());
    let mut res = next.run(req).with_context(cx.with_value(correlation)).await;
    let status = res.status();
    let elapsed = start.elapsed();
    cx.span().set_attribute(KeyValue::new(
        "http.response.status_code",
        i64::from(status.as_u16()),
    ));
    if status.is_server_error() {
        cx.span().set_status(Status::error("server error"));
    }
    cx.span().end();
    obs.metrics()
        .response(verb, &route, status.as_u16(), elapsed.as_secs_f64());
    ::tracing::info!(target:"rustra::operations",service=%obs.0.service,event="http",method=verb,
        route=%route,status=status.as_u16(),trace_id=%trace_id,request_id=%request_id,duration_us=elapsed.as_micros() as u64);
    if let Ok(value) = trace_id.parse() {
        res.headers_mut().insert("x-trace-id", value);
    }
    if let Ok(value) = request_id.parse() {
        res.headers_mut().insert("x-request-id", value);
    }
    res
}
