use crate::{App, Router};
use axum::{
    extract::Request,
    handler::Handler,
    http::Method,
    response::IntoResponse,
    routing::{MethodFilter, Route, on},
};
use std::{collections::BTreeMap, convert::Infallible};
use tower::{Layer, Service};

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum RouteError {
    #[error("Invalid route path {0}")]
    Invalid(String),
    #[error("Unsupported HTTP method {0}")]
    Method(Method),
    #[error("Conflicting route {0} {1}")]
    Conflict(Method, String),
}

/// Encode one dynamic segment without allowing it to add another path component.
pub fn encode_segment(value: impl std::fmt::Display) -> String {
    percent_encoding::utf8_percent_encode(&value.to_string(), percent_encoding::NON_ALPHANUMERIC)
        .to_string()
}

/// Checked registration for one application or a group of controller routes.
#[must_use]
#[derive(Default)]
pub struct Routes {
    router: Router,
    methods: BTreeMap<String, Vec<Method>>,
    paths: matchit::Router<()>,
}

impl Routes {
    pub fn new() -> Self {
        Self::default()
    }

    fn track(&mut self, method: Method, path: &str) -> Result<(), RouteError> {
        if !path.starts_with('/')
            || path.contains(['?', '#'])
            || path.split('/').any(|p| p.starts_with([':', '*']))
        {
            return Err(RouteError::Invalid(path.into()));
        }
        if !self.methods.contains_key(path) {
            self.paths.insert(path, ()).map_err(|error| match error {
                matchit::InsertError::Conflict { .. } => {
                    RouteError::Conflict(method.clone(), path.into())
                }
                _ => RouteError::Invalid(path.into()),
            })?;
        }
        let verbs = self.methods.entry(path.into()).or_default();
        if verbs.contains(&method) {
            return Err(RouteError::Conflict(method, path.into()));
        }
        verbs.push(method);
        Ok(())
    }

    pub fn at<T: 'static>(
        mut self,
        method: Method,
        path: &str,
        handler: impl Handler<T, ()>,
    ) -> Result<Self, RouteError> {
        let filter = MethodFilter::try_from(method.clone())
            .map_err(|_| RouteError::Method(method.clone()))?;
        self.track(method, path)?;
        self.router = self.router.route(path, on(filter, handler));
        Ok(self)
    }

    pub fn group(mut self, other: Self) -> Result<Self, RouteError> {
        for (path, methods) in other.methods {
            for verb in methods {
                self.track(verb, &path)?;
            }
        }
        self.router = self.router.merge(other.router);
        Ok(self)
    }

    /// Apply a Tower layer to the endpoints registered so far.
    pub fn layer<L>(mut self, layer: L) -> Self
    where
        L: Layer<Route> + Clone + Send + Sync + 'static,
        L::Service: Service<Request> + Clone + Send + Sync + 'static,
        <L::Service as Service<Request>>::Response: IntoResponse + 'static,
        <L::Service as Service<Request>>::Error: Into<Infallible> + 'static,
        <L::Service as Service<Request>>::Future: Send + 'static,
    {
        if !self.methods.is_empty() {
            self.router = self.router.route_layer(layer);
        }
        self
    }

    pub fn endpoints(&self) -> impl Iterator<Item = (&str, &Method)> {
        self.methods
            .iter()
            .flat_map(|(path, methods)| methods.iter().map(move |m| (path.as_str(), m)))
    }

    pub fn into_app(self) -> App {
        App {
            router: self.router,
        }
    }
}
