use crate::{Error, Request, Service};
use std::{
    any::{TypeId, type_name},
    marker::PhantomData,
};

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Id {
    pub(crate) ty: TypeId,
    name: &'static str,
    qualifier: Option<&'static str>,
}

impl Id {
    pub(crate) fn label(self) -> String {
        match self.qualifier {
            Some(q) => format!("{}[{q}]", self.name),
            None => self.name.into(),
        }
    }
    pub(crate) fn plain(self) -> bool {
        self.qualifier.is_none()
    }
}

pub struct Key<T>(pub(crate) Id, PhantomData<fn(T) -> T>);
impl<T> Copy for Key<T> {}
impl<T> Clone for Key<T> {
    fn clone(&self) -> Self {
        *self
    }
}

/// Identify a concrete type including its generic parameters.
pub fn key<T: Service>() -> Key<T> {
    Key(
        Id {
            ty: TypeId::of::<T>(),
            name: type_name::<T>(),
            qualifier: None,
        },
        PhantomData,
    )
}

impl<T> Key<T> {
    pub fn named(mut self, qualifier: &'static str) -> Self {
        self.0.qualifier = Some(qualifier);
        self
    }
    pub fn optional(self) -> Optional<T> {
        Optional(self)
    }
}

pub struct Optional<T>(Key<T>);

mod sealed {
    pub trait Sealed {}
}

/// The declared inputs completely describe a constructor's dependency edges.
pub trait Inputs: sealed::Sealed + Send + Sync + 'static {
    type Output;
    #[doc(hidden)]
    fn describe(&self, edges: &mut Vec<(Id, bool)>);
    #[doc(hidden)]
    fn load(&self, request: &Request<'_>) -> Result<Self::Output, Error>;
}
impl sealed::Sealed for () {}
impl Inputs for () {
    type Output = ();
    fn describe(&self, _: &mut Vec<(Id, bool)>) {}
    fn load(&self, _: &Request<'_>) -> Result<(), Error> {
        Ok(())
    }
}

impl<T: Service> sealed::Sealed for Key<T> {}
impl<T: Service> Inputs for Key<T> {
    type Output = std::sync::Arc<T>;
    fn describe(&self, edges: &mut Vec<(Id, bool)>) {
        edges.push((self.0, false));
    }
    fn load(&self, r: &Request<'_>) -> Result<Self::Output, Error> {
        r.get(*self)
    }
}

impl<T: Service> sealed::Sealed for Optional<T> {}
impl<T: Service> Inputs for Optional<T> {
    type Output = Option<std::sync::Arc<T>>;
    fn describe(&self, edges: &mut Vec<(Id, bool)>) {
        edges.push((self.0.0, true));
    }
    fn load(&self, r: &Request<'_>) -> Result<Self::Output, Error> {
        if r.container.providers.contains_key(&self.0.0) {
            r.get(self.0).map(Some)
        } else {
            Ok(None)
        }
    }
}

macro_rules! inputs {
    ($($arg:ident:$n:tt),+) => {
        impl<$($arg:Inputs),+> sealed::Sealed for ($($arg,)+){}
        impl<$($arg:Inputs),+> Inputs for ($($arg,)+){
            type Output=($($arg::Output,)+);
            fn describe(&self,edges:&mut Vec<(Id,bool)>){$(self.$n.describe(edges);)+}
            fn load(&self,r:&Request<'_>)->Result<Self::Output,Error>{Ok(($(self.$n.load(r)?,)+))}
        }
    }
}
inputs!(A:0,B:1);
inputs!(A:0,B:1,C:2);
inputs!(A:0,B:1,C:2,D:3);
inputs!(A:0,B:1,C:2,D:3,E:4);
inputs!(A:0,B:1,C:2,D:3,E:4,F:5);
