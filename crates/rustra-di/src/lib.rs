//! Explicit, typed dependency graphs.
mod graph;
mod inputs;
mod wiring;
pub use graph::Error;
use inputs::Id;
pub use inputs::{Inputs, Key, Optional, key};
use std::{
    any::Any,
    collections::{HashMap, HashSet},
    sync::{Arc, OnceLock},
};

pub trait Service: Any + Send + Sync {}
impl<T: Any + Send + Sync> Service for T {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Singleton,
    Request,
    Transient,
}

type Instance = Arc<dyn Any + Send + Sync>;
type Slot = OnceLock<Result<Instance, Error>>;
type Factory = Box<dyn Fn(&Request<'_>) -> Result<Instance, Error> + Send + Sync>;
struct Provider {
    module: &'static str,
    scope: Scope,
    deps: Vec<(Id, bool)>,
    create: Factory,
    singleton: Slot,
    index: usize,
}

#[must_use]
pub struct Module {
    name: &'static str,
    providers: Vec<(Id, Provider)>,
}

impl Module {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            providers: Vec::new(),
        }
    }

    pub fn include(mut self, module: Self) -> Self {
        self.providers.extend(module.providers);
        self
    }

    pub fn provide<T: Service, D: Inputs>(
        mut self,
        key: Key<T>,
        scope: Scope,
        inputs: D,
        ctor: impl Fn(D::Output) -> T + Send + Sync + 'static,
    ) -> Self {
        let mut deps = Vec::new();
        inputs.describe(&mut deps);
        let create: Factory = Box::new(move |req| Ok(Arc::new(ctor(inputs.load(req)?))));
        self.providers.push((
            key.0,
            Provider {
                module: self.name,
                scope,
                deps,
                create,
                singleton: Slot::new(),
                index: 0,
            },
        ));
        self
    }

    /// Replace an exact key in this builder only, before graph validation.
    pub fn replace<T: Service + Clone>(mut self, key: Key<T>, value: T) -> Self {
        self.providers.retain(|(id, _)| *id != key.0);
        self.provide(key, Scope::Singleton, (), move |_| value.clone())
    }

    pub fn build(self) -> Result<Container, Error> {
        let mut c = Container {
            providers: HashMap::new(),
            slots: 0,
        };
        let mut order = Vec::new();
        for (id, mut provider) in self.providers {
            if provider.scope == Scope::Request {
                provider.index = c.slots;
                c.slots += 1;
            }
            if c.providers.insert(id, provider).is_some() {
                return Err(Error::ambiguous(&[id]));
            }
            order.push(id);
        }
        let mut visited = HashSet::new();
        for root in order {
            c.audit(root, &mut visited)?;
        }
        Ok(c)
    }
}

pub struct Container {
    providers: HashMap<Id, Provider>,
    slots: usize,
}

impl Container {
    pub fn request(&self) -> Request<'_> {
        Request {
            container: self,
            slots: (0..self.slots).map(|_| Slot::new()).collect(),
        }
    }

    pub fn bindings(&self) -> Vec<(&'static str, String, Scope)> {
        let mut rows: Vec<_> = self
            .providers
            .iter()
            .map(|(key, p)| (p.module, key.label(), p.scope))
            .collect();
        rows.sort_by(|a, b| a.0.cmp(b.0).then(a.1.cmp(&b.1)));
        rows
    }
}

pub struct Request<'a> {
    container: &'a Container,
    slots: Vec<Slot>,
}

impl Request<'_> {
    pub fn get<T: Service>(&self, key: Key<T>) -> Result<Arc<T>, Error> {
        let id = key.0;
        let p = self.container.lookup(id, &[id])?.ok_or_else(|| {
            Error::new(
                "missing provider",
                &[id],
                "Register a provider for this key.",
            )
        })?;
        let make = || (p.create)(self);
        let value = match p.scope {
            Scope::Singleton => p.singleton.get_or_init(make).clone(),
            Scope::Request => self.slots[p.index].get_or_init(make).clone(),
            Scope::Transient => make(),
        }?;
        value.downcast::<T>().map_err(|_| {
            Error::new(
                "provider type mismatch",
                &[id],
                "Check the registered service type.",
            )
        })
    }
}
