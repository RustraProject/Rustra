//! Policies are conjunctive. The router denies every unregistered operation.
use serde_json::{Value, json};
use std::{
    collections::{BTreeSet, HashMap},
    sync::Arc,
};

pub type Params = HashMap<String, String>;
type Rule = Arc<dyn Fn(&Identity, &Params) -> bool + Send + Sync>;

/// Validated claims only. No credential or raw JWT is retained.
#[derive(Clone)]
pub struct Identity {
    pub subject: String,
    pub tenant: Option<String>,
    pub roles: BTreeSet<String>,
    pub scopes: BTreeSet<String>,
    pub expires_at: u64,
}

#[derive(Clone, Default)]
pub struct Policy {
    roles: BTreeSet<String>,
    scopes: BTreeSet<String>,
    tenant: Option<String>,
    owner: Option<String>,
    rules: Vec<Rule>,
    pub(crate) once: bool,
}

impl Policy {
    pub fn authenticated() -> Self {
        Self::default()
    }
    #[must_use]
    pub fn role(mut self, role: &str) -> Self {
        self.roles.insert(role.into());
        self
    }
    #[must_use]
    pub fn scope(mut self, scope: &str) -> Self {
        self.scopes.insert(scope.into());
        self
    }
    #[must_use]
    pub fn tenant(mut self, param: &str) -> Self {
        self.tenant = Some(param.into());
        self
    }
    #[must_use]
    pub fn owner(mut self, param: &str) -> Self {
        self.owner = Some(param.into());
        self
    }
    #[must_use]
    pub fn check(mut self, f: impl Fn(&Identity, &Params) -> bool + Send + Sync + 'static) -> Self {
        self.rules.push(Arc::new(f));
        self
    }
    /// Require a unique Idempotency-Key per principal and operation for the configured window.
    #[must_use]
    pub fn once(mut self) -> Self {
        self.once = true;
        self
    }
    pub fn permits(&self, user: &Identity, params: &Params) -> bool {
        !user.subject.is_empty()
            && self
                .roles
                .iter()
                .all(|v| !v.trim().is_empty() && user.roles.contains(v))
            && self
                .scopes
                .iter()
                .all(|v| !v.trim().is_empty() && user.scopes.contains(v))
            && self.tenant.as_ref().is_none_or(|key| {
                params
                    .get(key)
                    .is_some_and(|v| !v.is_empty() && Some(v) == user.tenant.as_ref())
            })
            && self
                .owner
                .as_ref()
                .is_none_or(|key| params.get(key) == Some(&user.subject))
            && self.rules.iter().all(|f| f(user, params))
    }
    /// Decorate P08 operation metadata using the same requirements enforced at runtime.
    pub fn describe(&self, mut op: Value, browser: bool) -> Value {
        op["security"] = json!([{"bearerAuth":[]}]);
        if browser {
            op["security"]
                .as_array_mut()
                .unwrap()
                .push(json!({"sessionCookie":[]}));
        }
        op["x-rustra-policy"] = json!({"roles":self.roles,"scopes":self.scopes,"tenantParameter":self.tenant,"ownerParameter":self.owner,"requiresIdempotencyKey":self.once});
        for (code, message) in [
            ("401", "Authentication required"),
            ("403", "Forbidden"),
            ("429", "Rate limited"),
        ] {
            if op["responses"][code].is_null() {
                op["responses"][code] = json!({"description":message});
            }
        }
        if self.once {
            op["responses"]["409"] = json!({"description":"Repeated request"});
            if op["parameters"].is_null() {
                op["parameters"] = json!([]);
            }
            if let Some(params) = op["parameters"].as_array_mut() {
                params.push(json!({"name":"Idempotency-Key","in":"header","required":true,"schema":{"type":"string"}}));
            }
        }
        op
    }
}

pub fn schemes(browser: bool) -> Value {
    let mut schemes = json!({"bearerAuth":{"type":"http","scheme":"bearer","bearerFormat":"JWT"}});
    if browser {
        schemes["sessionCookie"] =
            json!({"type":"apiKey","in":"cookie","name":crate::session::COOKIE});
    }
    schemes
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn missing_or_cross_tenant_attributes_never_grant_access() {
        let mut user = Identity {
            subject: "sam".into(),
            tenant: Some("a".into()),
            roles: ["reader".into()].into(),
            scopes: ["read".into()].into(),
            expires_at: 100,
        };
        let rule = Policy::authenticated()
            .role("reader")
            .scope("read")
            .tenant("org")
            .owner("user")
            .check(|_, p| p["org"] == "a");
        let p = Params::from([("org".into(), "a".into()), ("user".into(), "sam".into())]);
        assert!(rule.permits(&user, &p));
        assert!(!rule.permits(&user, &Params::new()));
        user.tenant = Some("b".into());
        assert!(!rule.permits(&user, &p));
        user.tenant = None;
        assert!(!rule.permits(&user, &p));
        user.tenant = Some("a".into());
        user.scopes.clear();
        assert!(!rule.permits(&user, &p));
        assert!(!Policy::authenticated().owner("org").permits(&user, &p));
        assert!(!Policy::authenticated().role("").permits(&user, &p));
    }
}
