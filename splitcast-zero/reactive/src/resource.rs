//! Typed host contract, identity, dependency capabilities, and native ownership.
use crate::graph::OrderRef;
use crate::{Error, Handover, Operation, Result};
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    fmt,
    marker::PhantomData,
    rc::Rc,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub(super) app: u64,
    pub(super) path: Rc<str>,
    pub(super) lineage: Rc<Vec<TypeId>>,
}
impl Key {
    pub(super) fn child(&self, name: &str) -> Result<Self> {
        if name.is_empty() || name.contains('/') {
            return Err(Error::new("key must be one nonempty path segment"));
        }
        Ok(Self {
            app: self.app,
            path: Rc::from(format!("{}/{}", self.path, name)),
            lineage: self.lineage.clone(),
        })
    }
}
impl fmt::Display for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.path)
    }
}

/// A reference denotes a resource identity, never a borrowed host handle.
pub struct Ref<R: Resource> {
    pub(super) key: Key,
    pub(super) marker: PhantomData<fn() -> R>,
}
impl<R: Resource> Clone for Ref<R> {
    fn clone(&self) -> Self {
        Self {
            key: self.key.clone(),
            marker: PhantomData,
        }
    }
}
impl<R: Resource> PartialEq for Ref<R> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}
impl<R: Resource> Eq for Ref<R> {}
impl<R: Resource> fmt::Debug for Ref<R> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.key.fmt(f)
    }
}
impl<R: Resource> Ref<R> {
    pub fn key(&self) -> &Key {
        &self.key
    }
}

/// Affine payload held by a host resource. Moving it to a dependent cannot
/// accidentally clone the payload or consume the same generation twice.
///
/// A shared observation cannot bypass the mount capability.
/// ```compile_fail,E0596
/// use splitcast_zero_reactive::{AffineResource, Result};
/// fn steal<R: AffineResource>(owner: &R) -> Result<R::Payload> {
///     owner.transfer()?.take()
/// }
/// ```
pub struct Transfer<T>(RefCell<Option<T>>);
impl<T> Transfer<T> {
    pub fn new(value: T) -> Self {
        Self(RefCell::new(Some(value)))
    }
    pub fn take(&mut self) -> Result<T> {
        self.claim()
    }
    fn claim(&self) -> Result<T> {
        self.0
            .try_borrow_mut()
            .map_err(|_| Error::new("transfer is borrowed"))?
            .take()
            .ok_or_else(|| Error::new("resource payload already transferred"))
    }
    pub fn is_available(&self) -> bool {
        self.0.borrow().is_some()
    }
}

/// Strict edges invalidate on any upstream change. Identity edges only
/// invalidate on replacement. Consume reserves one affine payload per generation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Edge {
    Strict,
    Watch,
    Identity,
    Consume,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency {
    pub(super) key: Key,
    pub(super) kind: TypeId,
    pub(super) edge: Edge,
}

/// Opt-in to retaining the consumer across identity-preserving upstream updates.
pub struct Identity<R: Resource>(Ref<R>);
/// A generation-scoped exclusive ownership dependency.
pub struct Consume<R: AffineResource>(Ref<R>);
/// Revision dependency with health checks but no host access.
pub struct Watch<R: Resource>(Ref<R>);
impl Edge {
    pub(super) fn pins_revision(self) -> bool {
        matches!(self, Self::Strict | Self::Watch)
    }
}
impl<R: Resource> Identity<R> {
    pub fn reference(&self) -> &Ref<R> {
        &self.0
    }
}
impl<R: AffineResource> Consume<R> {
    pub fn reference(&self) -> &Ref<R> {
        &self.0
    }
}
macro_rules! reference_input {
    ($name:ident, $bound:ident) => {
        impl<R: $bound> $name<R> {
            pub fn new(reference: Ref<R>) -> Self {
                Self(reference)
            }
        }
        impl<R: $bound> Clone for $name<R> {
            fn clone(&self) -> Self {
                Self(self.0.clone())
            }
        }
        impl<R: $bound> PartialEq for $name<R> {
            fn eq(&self, other: &Self) -> bool {
                self.0 == other.0
            }
        }
        impl<R: $bound> Eq for $name<R> {}
        impl<R: $bound> Inputs for $name<R> {
            fn dependencies(&self) -> Vec<Dependency> {
                vec![Dependency {
                    key: self.0.key.clone(),
                    kind: TypeId::of::<R>(),
                    edge: Edge::$name,
                }]
            }
        }
    };
}
reference_input!(Identity, Resource);
reference_input!(Consume, AffineResource);
reference_input!(Watch, Resource);

pub trait AffineResource: Resource {
    type Payload;
    fn transfer(&self) -> Result<&Transfer<Self::Payload>>;
}

/// Typed inputs describe both the edges and the bindings, without duplicate declarations.
pub trait Inputs: Clone + Eq + 'static {
    fn dependencies(&self) -> Vec<Dependency>;
}
impl Inputs for () {
    fn dependencies(&self) -> Vec<Dependency> {
        vec![]
    }
}
impl<T: Inputs> Inputs for Option<T> {
    fn dependencies(&self) -> Vec<Dependency> {
        self.as_ref().map_or_else(Vec::new, Inputs::dependencies)
    }
}
impl<R: Resource> Inputs for Ref<R> {
    fn dependencies(&self) -> Vec<Dependency> {
        vec![Dependency {
            key: self.key.clone(),
            kind: TypeId::of::<R>(),
            edge: Edge::Strict,
        }]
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

/// In-place reconciliation is one indivisible contract.
/// Without a writer the only legal change is replacement.
/// ```compile_fail
/// use splitcast_zero_reactive::{Resource, Update};
/// fn incomplete<R: Resource>() -> Update<R> {
///     Update { accepts: |_, _| true }
/// }
/// ```
pub struct Update<R: Resource> {
    pub accepts: fn(&R::Props, &R::Props) -> bool,
    pub apply: fn(&mut R, &R::Props, &R::Inputs, &Access<'_>) -> Result<()>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Retirement {
    Pending,
    Awaiting,
    Ready,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Readiness {
    Pending,
    Awaiting,
    Ready,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Health {
    Current,
    Replace,
}

/// Host contract:
/// - Error::rejected attests no unowned native effect on failed acquisition.
///   Other errors/panics protect the acquired dependency generations indefinitely.
/// - update must preserve identity; partial failure revokes this generation.
/// - Awaiting means the host delivers an actual completion using Access::operation.
///   Pending is a repeatable polling contract for the same operation.
/// - retire is repeatable, including after a failed update. Ready certifies Drop is safe.
/// - Pending retains the handle AND its dependencies. Never fabricate completion.
/// - host methods may not retain borrowed Access references.
/// A physically exclusive claim, independent of logical component identity.
/// The host selects a namespace and physical identifier. The native
/// subsystem must still enforce exclusion across processes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct ExclusiveKey(TypeId, u64);
impl ExclusiveKey {
    pub fn of<T: 'static>(physical: u64) -> Self {
        Self(TypeId::of::<T>(), physical)
    }
}

pub trait Resource: Sized + 'static {
    type Props: Clone + Eq + 'static;
    type Inputs: Inputs;
    fn mount(props: &Self::Props, inputs: &Self::Inputs, access: &Access<'_>) -> Result<Self>;
    fn ready(
        &mut self,
        _props: &Self::Props,
        _inputs: &Self::Inputs,
        _access: &Access<'_>,
    ) -> Result<Readiness> {
        Ok(Readiness::Ready)
    }
    fn observe(
        &self,
        _props: &Self::Props,
        _inputs: &Self::Inputs,
        _access: &Access<'_>,
    ) -> Result<Health> {
        Ok(Health::Current)
    }
    /// Opt in only with a native proof that preparation can overlap. Parallel
    /// additionally guarantees that old-generation failure cannot invalidate
    /// the new owner. The runtime permits at most two owners per logical key.
    fn handover(_old: &Self::Props, _new: &Self::Props) -> Handover {
        Handover::Exclusive
    }
    fn exclusive(_props: &Self::Props) -> Option<ExclusiveKey> {
        None
    }
    const UPDATE: Option<Update<Self>> = None;
    fn retire(
        &mut self,
        props: &Self::Props,
        inputs: &Self::Inputs,
        access: &Access<'_>,
    ) -> Result<Retirement>;
}

/// A bounded or foreground operation owned by a resource generation.
/// The runtime supplies only declared, ready dependencies. The operation
/// runs synchronously on the caller's thread, outside reconciliation.
/// Each mounted generation can be invoked at most once, including failure.
pub trait Task: Resource {
    type Output;
    fn run(
        &mut self,
        props: &Self::Props,
        inputs: &Self::Inputs,
        access: &Access<'_>,
    ) -> Result<Self::Output>;
}

pub(super) fn typed<T: 'static>(value: &dyn Any) -> Result<&T> {
    value
        .downcast_ref::<T>()
        .ok_or_else(|| Error::new("mounted declaration type mismatch"))
}

pub(super) trait Host {
    fn any(&self) -> &dyn Any;
    fn any_mut(&mut self) -> &mut dyn Any;
    fn ready(
        &mut self,
        props: &dyn Any,
        inputs: &dyn Any,
        access: &Access<'_>,
    ) -> Result<Readiness>;
    fn observe(&self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Health>;
    fn retire(
        &mut self,
        props: &dyn Any,
        inputs: &dyn Any,
        access: &Access<'_>,
    ) -> Result<Retirement>;
}
impl<R: Resource> Host for R {
    fn any(&self) -> &dyn Any {
        self
    }
    fn any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn ready(
        &mut self,
        props: &dyn Any,
        inputs: &dyn Any,
        access: &Access<'_>,
    ) -> Result<Readiness> {
        Resource::ready(self, typed(props)?, typed(inputs)?, access)
    }
    fn observe(&self, props: &dyn Any, inputs: &dyn Any, access: &Access<'_>) -> Result<Health> {
        Resource::observe(self, typed(props)?, typed(inputs)?, access)
    }
    fn retire(
        &mut self,
        props: &dyn Any,
        inputs: &dyn Any,
        access: &Access<'_>,
    ) -> Result<Retirement> {
        Resource::retire(self, typed(props)?, typed(inputs)?, access)
    }
}

/// Reverse incidence of physical bindings, counted by the lifetime they pin.
/// Duplicate edges count separately. A consumer still pins its producers while
/// preparing, revoked, waiting for completion, or temporarily out for a callback.
#[derive(Default)]
pub(super) struct Readers {
    revision: usize,
    identity: usize,
}
impl Readers {
    fn count(&mut self, edge: Edge) -> &mut usize {
        if edge.pins_revision() {
            &mut self.revision
        } else {
            &mut self.identity
        }
    }

    pub(super) fn pins_revision(&self) -> bool {
        self.revision != 0
    }

    pub(super) fn pins_owner(&self) -> bool {
        self.pins_revision() || self.identity != 0
    }
}

pub(super) struct Mounted {
    // Keep the exact declaration accepted by the native host, even while
    // a successor is desired or an obsolete generation is draining.
    pub(super) spec: Rc<dyn crate::graph::Declaration>,
    pub(super) key: Key,
    pub(super) deps: Vec<Binding>,
    pub(super) readers: Readers,
    pub(super) host: Box<dyn Host>,
    pub(super) phase: crate::model::Phase,
    pub(super) generation: u64,
    pub(super) revision: u64,
    pub(super) claimed: bool,
    pub(super) invoked: bool,
    pub(super) retire_after: Vec<OrderRef>,
    pub(super) operation: Option<PendingOperation>,
    pub(super) policy: Handover,
}
/// Native bindings are immutable for the lifetime of a physical owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Binding {
    pub(super) dependency: Dependency,
    pub(super) generation: u64,
}
#[derive(Clone, Copy, Debug)]
pub(super) struct PendingOperation {
    pub(super) ticket: Operation,
    pub(super) external: bool,
}
#[derive(Default)]
pub(super) struct Registry {
    pub(super) owners: BTreeMap<u64, Mounted>,
    // The primary may be preparing or draining; only Published is usable.
    pub(super) primary: BTreeMap<Key, u64>,
    pub(super) candidates: BTreeMap<Key, u64>,
    pub(super) hidden: BTreeSet<u64>,
}
impl Registry {
    // Check the incremental index against a direct multiset interpretation
    // at stable registry boundaries, including after failed host calls.
    #[cfg(debug_assertions)]
    pub(super) fn check_readers(&self) {
        let mut expected = BTreeMap::<u64, (usize, usize)>::new();
        for node in self.owners.values() {
            for binding in &node.deps {
                assert!(binding.generation < node.generation);
                assert!(self.owners.contains_key(&binding.generation));
                let counts = expected.entry(binding.generation).or_default();
                match binding.dependency.edge {
                    Edge::Watch | Edge::Strict => counts.0 += 1,
                    Edge::Identity | Edge::Consume => counts.1 += 1,
                }
            }
        }
        for (id, node) in &self.owners {
            assert_eq!(
                (node.readers.revision, node.readers.identity),
                expected.remove(id).unwrap_or_default()
            );
        }
    }

    pub(super) fn current(&self, key: &Key) -> Option<&Mounted> {
        self.primary.get(key).and_then(|id| self.owners.get(id))
    }
    pub(super) fn published(&self, key: &Key) -> Option<&Mounted> {
        self.current(key).filter(|n| n.phase.published())
    }
    pub(super) fn usable(&self, generation: u64) -> bool {
        !self.hidden.contains(&generation)
            && self
                .owners
                .get(&generation)
                .is_some_and(|n| n.phase.published())
    }
    pub(super) fn bind(&self, deps: &[Dependency]) -> Result<Vec<Binding>> {
        deps.iter()
            .map(|d| {
                let owner = self
                    .published(&d.key)
                    .filter(|n| n.spec.kind() == d.kind && !self.hidden.contains(&n.generation))
                    .ok_or_else(|| Error::new(format!("dependency unavailable: {}", d.key)))?;
                Ok(Binding {
                    dependency: d.clone(),
                    generation: owner.generation,
                })
            })
            .collect()
    }
    fn reader_count(&mut self, binding: &Binding) -> &mut usize {
        self.owners
            .get_mut(&binding.generation)
            .expect("a bound producer outlives its consumer")
            .readers
            .count(binding.dependency.edge)
    }

    // Link and unlink are the only lifetime boundaries. Ordinary callback
    // extraction/reinsertion changes neither generation nor binding.
    pub(super) fn link(&mut self, node: Mounted, candidate: bool) {
        for binding in &node.deps {
            *self.reader_count(binding) += 1;
        }
        let index = if candidate {
            &mut self.candidates
        } else {
            &mut self.primary
        };
        index.insert(node.key.clone(), node.generation);
        self.owners.insert(node.generation, node);
    }

    pub(super) fn unlink(&mut self, node: &Mounted) {
        // Any later native Drop failure transfers protection to the fault
        // record before another operation can be admitted.
        for binding in &node.deps {
            *self.reader_count(binding) -= 1;
        }
        if self.primary.get(&node.key) == Some(&node.generation) {
            self.primary.remove(&node.key);
        }
        if self.candidates.get(&node.key) == Some(&node.generation) {
            self.candidates.remove(&node.key);
        }
    }
}

pub(super) fn host_call<T>(call: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .map_err(|_| Error::new("host callback panicked"))?
}

#[derive(Clone, Copy)]
pub(super) enum Callback {
    Mount,
    Live,
    Operation(Operation),
}

/// Only declared, mounted dependencies are accessible to host callbacks.
pub struct Access<'a> {
    pub(super) registry: &'a Registry,
    pub(super) allowed: &'a [Binding],
    pub(super) callback: Callback,
}
impl Access<'_> {
    /// Present only while invoking a readiness or retirement operation.
    pub fn operation(&self) -> Option<Operation> {
        match self.callback {
            Callback::Operation(ticket) => Some(ticket),
            Callback::Mount | Callback::Live => None,
        }
    }

    pub fn take<R: AffineResource>(&self, input: &Consume<R>) -> Result<R::Payload> {
        if !matches!(self.callback, Callback::Mount)
            || !self.allowed.iter().any(|b| {
                b.dependency.key == input.0.key
                    && b.dependency.kind == TypeId::of::<R>()
                    && b.dependency.edge == Edge::Consume
            })
        {
            return Err(Error::new("undeclared affine consumption"));
        }
        self.get(input.reference())?.transfer()?.claim()
    }

    pub fn check_dependencies(&self) -> Result<()> {
        for binding in self.allowed {
            let dep = &binding.dependency;
            let node = self
                .registry
                .owners
                .get(&binding.generation)
                .filter(|n| n.spec.kind() == dep.kind && self.registry.usable(binding.generation))
                .ok_or_else(|| Error::new(format!("dependency unavailable: {}", dep.key)))?;
            let access = Access {
                registry: self.registry,
                allowed: &node.deps,
                callback: Callback::Live,
            };
            match host_call(|| {
                node.host
                    .observe(node.spec.props(), node.spec.inputs(), &access)
            })? {
                Health::Current => {}
                Health::Replace => {
                    return Err(Error::new(format!(
                        "dependency changed during task: {}",
                        dep.key
                    )));
                }
            }
        }
        Ok(())
    }

    /// Resolve the exact physical generation acquired by this owner, never
    /// the current logical publication. Cleanup access permits disposal of a
    /// revoked generation; it is NOT authorization for new media operations.
    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> {
        let kind = TypeId::of::<R>();
        let binding = self
            .allowed
            .iter()
            .find(|b| {
                b.dependency.edge != Edge::Watch
                    && b.dependency.key == reference.key
                    && b.dependency.kind == kind
            })
            .ok_or_else(|| Error::new(format!("undeclared dependency {}", reference.key)))?;
        let node = self
            .registry
            .owners
            .get(&binding.generation)
            .filter(|n| {
                self.operation()
                    .is_some_and(|op| op.kind() == crate::OperationKind::Retirement)
                    || (n.phase.published() && !self.registry.hidden.contains(&binding.generation))
            })
            .ok_or_else(|| Error::new(format!("dependency unavailable: {}", reference.key)))?;
        node.host
            .any()
            .downcast_ref::<R>()
            .ok_or_else(|| Error::new(format!("wrong dependency type: {}", reference.key)))
    }
}
