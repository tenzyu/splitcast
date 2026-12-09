//! Typed host contract, identity, dependency capabilities, and native ownership.
use crate::{Error, Result};
use crate::graph::OrderRef;
use std::{any::{Any, TypeId}, cell::RefCell, collections::BTreeMap,
    fmt, marker::PhantomData, rc::Rc};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key { pub(super) app: u64, pub(super) path: Rc<str>, pub(super) lineage: Rc<Vec<TypeId>> }
impl Key {
    pub(super) fn child(&self, name: &str) -> Result<Self> {
        if name.is_empty() || name.contains('/') {
            return Err(Error::new("key must be one nonempty path segment"));
        }
        Ok(Self { app: self.app, path: Rc::from(format!("{}/{}", self.path, name)), lineage: self.lineage.clone() })
    }
}
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.path) }
}

/// A reference denotes a resource identity, never a borrowed host handle.
pub struct Ref<R: Resource> { pub(super) key: Key, pub(super) marker: PhantomData<fn() -> R> }
impl<R: Resource> Clone for Ref<R> {
    fn clone(&self) -> Self { Self { key: self.key.clone(), marker: PhantomData } }
}
impl<R: Resource> PartialEq for Ref<R> {
    fn eq(&self, other: &Self) -> bool { self.key == other.key }
}
impl<R: Resource> Eq for Ref<R> {}
impl<R: Resource> fmt::Debug for Ref<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.key.fmt(f) }
}
impl<R: Resource> Ref<R> { pub fn key(&self) -> &Key { &self.key } }

/// Affine payload held by a host resource. Moving it to a dependent cannot
/// accidentally clone the payload or consume the same generation twice.
pub struct Transfer<T>(RefCell<Option<T>>);
impl<T> Transfer<T> {
    pub fn new(value: T) -> Self { Self(RefCell::new(Some(value))) }
    pub fn take(&self) -> Result<T> {
        self.0.try_borrow_mut().map_err(|_| Error::new("transfer is borrowed"))?
            .take().ok_or_else(|| Error::new("resource payload already transferred"))
    }
    pub fn is_available(&self) -> bool { self.0.borrow().is_some() }
}

/// Strict edges invalidate on any upstream change. Identity edges only
/// invalidate on replacement. Consume reserves one affine payload per generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge { Strict, Identity, Consume }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency { pub(super) key: Key, pub(super) kind: TypeId, pub(super) edge: Edge }

/// Opt-in to retaining the consumer across identity-preserving upstream updates.
pub struct Identity<R: Resource>(Ref<R>);
/// A generation-scoped exclusive ownership dependency.
pub struct Consume<R: Resource>(Ref<R>);
macro_rules! reference_input {
    ($name:ident, $edge:ident) => {
        impl<R: Resource> $name<R> {
            pub fn new(reference: Ref<R>) -> Self { Self(reference) }
            pub fn reference(&self) -> &Ref<R> { &self.0 }
        }
        impl<R: Resource> Clone for $name<R> {
            fn clone(&self) -> Self { Self(self.0.clone()) }
        }
        impl<R: Resource> PartialEq for $name<R> {
            fn eq(&self, other: &Self) -> bool { self.0 == other.0 }
        }
        impl<R: Resource> Eq for $name<R> {}
        impl<R: Resource> Inputs for $name<R> {
            fn dependencies(&self) -> Vec<Dependency> {
                vec![Dependency { key: self.0.key.clone(), kind: TypeId::of::<R>(), edge: Edge::$edge }]
            }
        }
    };
}
reference_input!(Identity, Identity);
reference_input!(Consume, Consume);

pub trait AffineResource: Resource {
    type Payload;
    fn transfer(&self) -> &Transfer<Self::Payload>;
}

/// Typed inputs describe both the edges and the bindings, without duplicate declarations.
pub trait Inputs: Clone + Eq + 'static {
    fn dependencies(&self) -> Vec<Dependency>;
}
impl Inputs for () { fn dependencies(&self) -> Vec<Dependency> { vec![] } }
impl<T: Inputs> Inputs for Option<T> {
    fn dependencies(&self) -> Vec<Dependency> {
        self.as_ref().map_or_else(Vec::new, Inputs::dependencies)
    }
}
impl<R: Resource> Inputs for Ref<R> {
    fn dependencies(&self) -> Vec<Dependency> {
        vec![Dependency { key: self.key.clone(), kind: TypeId::of::<R>(), edge: Edge::Strict }]
    }
}
macro_rules! tuple_inputs {
    ($($t:ident:$i:tt),+) => {
        impl<$($t: Inputs),+> Inputs for ($($t,)+) {
            fn dependencies(&self) -> Vec<Dependency> {
                let mut out = Vec::new();
                $(out.extend(self.$i.dependencies());)+
                out
            }
        }
    };
}
tuple_inputs!(A:0,B:1);
tuple_inputs!(A:0,B:1,C:2);
tuple_inputs!(A:0,B:1,C:2,D:3);
tuple_inputs!(A:0,B:1,C:2,D:3,E:4);
tuple_inputs!(A:0,B:1,C:2,D:3,E:4,F:5);
tuple_inputs!(A:0,B:1,C:2,D:3,E:4,F:5,G:6);
tuple_inputs!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Change { Update, Replace }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retirement { Pending, Ready }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness { Pending, Ready }
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health { Current, Replace }

/// Host contract:
/// - mount failure owns its partial cleanup (nothing is published to the runtime).
/// - update must preserve identity; failure may be partial and faults the runtime.
/// - retire is repeatable, including after a failed update. Ready certifies Drop is safe.
/// - Pending retains the handle AND its dependencies. Never fabricate completion.
/// - host methods may not retain borrowed Access references.
pub trait Resource: Sized + 'static {
    type Props: Clone + Eq + 'static;
    type Inputs: Inputs;
    fn mount(props: &Self::Props, inputs: &Self::Inputs, access: &Access<'_>) -> Result<Self>;
    fn ready(&mut self, _props: &Self::Props, _inputs: &Self::Inputs, _access: &Access<'_>) -> Result<Readiness> { Ok(Readiness::Ready) }
    fn observe(&self, _props: &Self::Props, _inputs: &Self::Inputs, _access: &Access<'_>) -> Result<Health> { Ok(Health::Current) }
    fn change(_old: &Self::Props, _new: &Self::Props) -> Change { Change::Replace }
    fn update(&mut self, _props: &Self::Props, _inputs: &Self::Inputs, _access: &Access<'_>) -> Result<()> {
        Err(Error::new("host selected Update without implementing update"))
    }
    fn retire(&mut self, props: &Self::Props, inputs: &Self::Inputs, access: &Access<'_>) -> Result<Retirement>;
}

/// A bounded or foreground operation owned by a resource generation.
/// The runtime supplies only declared, ready dependencies. The operation
/// runs synchronously on the caller's thread, outside reconciliation.
/// Each mounted generation can be invoked at most once, including failure.
pub trait Task: Resource {
    type Output;
    fn run(&mut self, props: &Self::Props, inputs: &Self::Inputs, access: &Access<'_>) -> Result<Self::Output>;
}

pub(super) fn typed<T: 'static>(value: &dyn Any) -> Result<&T> {
    value.downcast_ref::<T>().ok_or_else(|| Error::new("mounted declaration type mismatch"))
}

pub(super) trait Host {
    fn any(&self) -> &dyn Any;
    fn any_mut(&mut self) -> &mut dyn Any;
    fn ready(&mut self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Readiness>;
    fn observe(&self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Health>;
    fn retire(&mut self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Retirement>;
}
impl<R: Resource> Host for R {
    fn any(&self) -> &dyn Any { self }
    fn any_mut(&mut self) -> &mut dyn Any { self }
    fn ready(&mut self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Readiness> {
        Resource::ready(self, typed(props)?, typed(inputs)?, access)
    }
    fn observe(&self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Health> {
        Resource::observe(self, typed(props)?, typed(inputs)?, access)
    }
    fn retire(&mut self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Retirement> {
        Resource::retire(self, typed(props)?, typed(inputs)?, access)
    }
}

pub(super) struct Mounted {
    pub(super) kind: TypeId,
    pub(super) props: Box<dyn Any>,
    pub(super) inputs: Box<dyn Any>,
    pub(super) deps: Vec<Dependency>,
    pub(super) host: Box<dyn Host>,
    pub(super) phase: crate::model::Phase,
    pub(super) generation: u64,
    pub(super) revision: u64,
    pub(super) claimed: bool,
    pub(super) invoked: bool,
    pub(super) retire_after: Vec<OrderRef>,
}
pub(super) type MountedGraph = BTreeMap<Key, Mounted>;

pub(super) fn host_call<T>(call: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .map_err(|_| Error::new("host callback panicked"))?
}

/// Only declared, mounted dependencies are accessible to host callbacks.
pub struct Access<'a> { pub(super) mounted: &'a MountedGraph, pub(super) allowed: &'a [Dependency], pub(super) mounting: bool }
impl Access<'_> {
    pub fn take<R: AffineResource>(&self, input: &Consume<R>) -> Result<R::Payload> {
        if !self.mounting || !self.allowed.iter().any(|d| d.key == input.0.key && d.kind == TypeId::of::<R>() && d.edge == Edge::Consume) {
            return Err(Error::new("undeclared affine consumption"));
        }
        self.get(input.reference())?.transfer().take()
    }

    /// Observe only this operation's declared dependencies. This never
    /// reconciles or replaces a resource while a task borrows its graph.
    /// Drift is an error; the task must yield before any new commit.
    pub fn check_dependencies(&self) -> Result<()> {
        for dep in self.allowed {
            let node = self.mounted.get(&dep.key)
                .filter(|n| n.kind == dep.kind && n.phase.published())
                .ok_or_else(|| Error::new(format!("dependency unavailable: {}", dep.key)))?;
            let access = Access { mounted: self.mounted, allowed: &node.deps, mounting: false };
            match host_call(|| node.host.observe(node.props.as_ref(), node.inputs.as_ref(), &access))? {
                Health::Current => {},
                Health::Replace => return Err(Error::new(format!("dependency changed during task: {}", dep.key))),
            }
        }
        Ok(())
    }

    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> {
        let kind = TypeId::of::<R>();
        if !self.allowed.iter().any(|d| d.key == reference.key && d.kind == kind) {
            return Err(Error::new(format!("undeclared dependency {}", reference.key)));
        }
        let node = self.mounted.get(&reference.key)
            .filter(|n| n.phase.published())
            .ok_or_else(|| Error::new(format!("dependency unavailable: {}", reference.key)))?;
        node.host.any().downcast_ref::<R>()
            .ok_or_else(|| Error::new(format!("wrong dependency type: {}", reference.key)))
    }
}
