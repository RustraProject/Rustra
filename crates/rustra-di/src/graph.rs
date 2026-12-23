use crate::{Container, Provider, Scope, inputs::Id};
use std::collections::HashSet;

#[derive(Clone, Debug)]
pub struct Error {
    pub reason: &'static str,
    pub path: Vec<String>,
    pub hint: &'static str,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} at {}. {}",
            self.reason,
            self.path.join(" -> "),
            self.hint
        )
    }
}
impl std::error::Error for Error {}

impl Error {
    pub(crate) fn new(reason: &'static str, path: &[Id], hint: &'static str) -> Self {
        Self {
            reason,
            path: path.iter().map(|k| k.label()).collect(),
            hint,
        }
    }
    pub(crate) fn ambiguous(path: &[Id]) -> Self {
        Self::new(
            "ambiguous provider",
            path,
            "Give providers distinct names and select one with named().",
        )
    }
}

impl Container {
    pub(crate) fn lookup(&self, id: Id, path: &[Id]) -> Result<Option<&Provider>, Error> {
        if let Some(p) = self.providers.get(&id) {
            return Ok(Some(p));
        }
        if id.plain()
            && self
                .providers
                .keys()
                .filter(|k| k.ty == id.ty)
                .take(2)
                .count()
                > 1
        {
            return Err(Error::ambiguous(path));
        }
        Ok(None)
    }
    pub(crate) fn audit(&self, root: Id, visited: &mut HashSet<(Id, bool)>) -> Result<(), Error> {
        let mut path = Vec::new();
        self.visit(root, false, false, &mut path, visited)
    }
    fn visit(
        &self,
        id: Id,
        optional: bool,
        in_singleton: bool,
        path: &mut Vec<Id>,
        visited: &mut HashSet<(Id, bool)>,
    ) -> Result<(), Error> {
        if path.contains(&id) {
            path.push(id);
            return Err(Error::new(
                "dependency cycle",
                path,
                "Break the cycle by extracting a shared service.",
            ));
        }
        if visited.contains(&(id, in_singleton)) {
            return Ok(());
        }
        path.push(id);
        let Some(p) = self.lookup(id, path)? else {
            if optional {
                path.pop();
                return Ok(());
            }
            return Err(Error::new(
                "missing provider",
                path,
                "Register the required type and qualifier or mark this edge optional.",
            ));
        };
        if in_singleton && p.scope == Scope::Request {
            return Err(Error::new(
                "singleton captures request state",
                path,
                "Make the consumer request-scoped or pass request state at call time.",
            ));
        }
        for &(child, opt) in &p.deps {
            self.visit(
                child,
                opt,
                in_singleton || p.scope == Scope::Singleton,
                path,
                visited,
            )?;
        }
        path.pop();
        visited.insert((id, in_singleton));
        Ok(())
    }
}
