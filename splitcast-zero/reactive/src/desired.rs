//! Pure desired-state values. No renderer, scheduler or native operation here.
use crate::{AffineResource, Watch, App, Consume, Identity, Inputs, Key, Ref,
    Resource, Result, Scope, Task};
use crate::graph::{Lifecycle, OrderRef};
use std::{any::TypeId, marker::PhantomData, rc::Rc};

/// A typed symbolic identity, local to a component. Copying a slot does not
/// allocate, acquire a host, or read the mounted graph.
pub struct Slot<R: Resource> { name: &'static str, marker: PhantomData<fn() -> R> }
impl<R: Resource> Copy for Slot<R> {}
impl<R: Resource> Clone for Slot<R> { fn clone(&self) -> Self { *self } }
impl<R: Resource> Slot<R> {
    pub const fn new(name: &'static str) -> Self { Self { name, marker: PhantomData } }
    pub fn when(self, enabled: bool) -> Option<Self> { enabled.then_some(self) }
    /// ```compile_fail
    /// use splitcast_zero_reactive::{Slot, Resource};
    /// fn reserve<R: Resource>(slot: Slot<R>) { slot.consume(); }
    /// ```
    pub fn consume(self) -> Consumed<R> where R: AffineResource { Consumed(self) }
    pub fn identity(self) -> Identified<R> { Identified(self) }
    pub fn with<I: ResolveInputs<Resolved = R::Inputs>>(self, props: &R::Props, inputs: I) -> Node<R,I> {
        Node { slot: self, props: props.clone(), inputs, start: vec![], retire: vec![] }
    }
    fn order_ref(self) -> OrderSlot { OrderSlot { name: self.name, kind: TypeId::of::<R>() } }
}
pub struct Consumed<R: AffineResource>(Slot<R>);
pub struct Identified<R: Resource>(Slot<R>);

/// Resolve symbolic inputs within the current component's identity scope.
/// Host callbacks still receive the existing typed Inputs/Access contract.
pub trait ResolveInputs {
    type Resolved: Inputs;
    fn resolve(self, scope: &Scope<'_>) -> Result<Self::Resolved>;
}
impl ResolveInputs for () {
    type Resolved = ();
    fn resolve(self, _: &Scope<'_>) -> Result<()> { Ok(()) }
}
impl<R: Resource> ResolveInputs for Slot<R> {
    type Resolved = Ref<R>;
    fn resolve(self, scope: &Scope<'_>) -> Result<Self::Resolved> { scope.reference(self.name) }
}
impl<R: AffineResource> ResolveInputs for Consumed<R> {
    type Resolved = Consume<R>;
    fn resolve(self, scope: &Scope<'_>) -> Result<Self::Resolved> { Ok(Consume::new(self.0.resolve(scope)?)) }
}
impl<R: Resource> ResolveInputs for Identified<R> {
    type Resolved = Identity<R>;
    fn resolve(self, scope: &Scope<'_>) -> Result<Self::Resolved> { Ok(Identity::new(self.0.resolve(scope)?)) }
}
impl<R: Resource> ResolveInputs for Ref<R> {
    type Resolved = Self;
    fn resolve(self, _: &Scope<'_>) -> Result<Self> { Ok(self) }
}
impl<R: AffineResource> ResolveInputs for Consume<R> {
    type Resolved = Self;
    fn resolve(self, _: &Scope<'_>) -> Result<Self> { Ok(self) }
}
impl<R: Resource> ResolveInputs for Watch<R> {
    type Resolved = Self;
    fn resolve(self, _: &Scope<'_>) -> Result<Self> { Ok(self) }
}
impl<R: Resource> ResolveInputs for Identity<R> {
    type Resolved = Self;
    fn resolve(self, _: &Scope<'_>) -> Result<Self> { Ok(self) }
}
impl<T: ResolveInputs> ResolveInputs for Option<T> {
    type Resolved = Option<T::Resolved>;
    fn resolve(self, scope: &Scope<'_>) -> Result<Self::Resolved> {
        self.map(|input| input.resolve(scope)).transpose()
    }
}
macro_rules! resolve_tuple {
    ($($t:ident:$i:tt),+) => {
        impl<$($t: ResolveInputs),+> ResolveInputs for ($($t,)+) {
            type Resolved = ($($t::Resolved,)+);
            fn resolve(self, scope: &Scope<'_>) -> Result<Self::Resolved> {
                Ok(($(self.$i.resolve(scope)?,)+))
            }
        }
    };
}
resolve_tuple!(A:0,B:1);
resolve_tuple!(A:0,B:1,C:2);
resolve_tuple!(A:0,B:1,C:2,D:3);
resolve_tuple!(A:0,B:1,C:2,D:3,E:4);
resolve_tuple!(A:0,B:1,C:2,D:3,E:4,F:5);
resolve_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6);
resolve_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7);

struct OrderSlot { name: &'static str, kind: TypeId }
impl OrderSlot {
    fn resolve(self, scope: &Scope<'_>) -> Result<OrderRef> {
        Ok(OrderRef { key: scope.path.child(self.name)?, kind: self.kind })
    }
}

/// A declaration is a value. Tuple composition and Option are ordinary Rust,
/// not a second execution model or a DSL requiring a procedural macro.
#[must_use]
pub struct Node<R: Resource, I> {
    slot: Slot<R>, props: R::Props, inputs: I, start: Vec<OrderSlot>, retire: Vec<OrderSlot>,
}
impl<R: Resource, I> Node<R,I> {
    /// Start after the predecessor is ready. No handle access or invalidation
    /// is implied. A supplied predecessor must be declared. Pass None
    /// to omit the constraint for an absent optional resource.
    pub fn start_after<D: Resource>(mut self, predecessor: impl Into<Option<Slot<D>>>) -> Self {
        if let Some(p) = predecessor.into() { self.start.push(p.order_ref()); }
        self
    }
    /// Among nodes being retired, this node must retire after predecessor.
    /// Does not force a retained predecessor to unmount. A failed/pending
    /// predecessor blocks this node when both are retiring.
    pub fn retire_after<D: Resource>(mut self, predecessor: impl Into<Option<Slot<D>>>) -> Self {
        if let Some(p) = predecessor.into() { self.retire.push(p.order_ref()); }
        self
    }
}

pub trait Desired {
    fn describe(self, scope: &mut Scope<'_>) -> Result<()>;
}
impl Desired for () {
    fn describe(self, _: &mut Scope<'_>) -> Result<()> { Ok(()) }
}
impl<T: Desired> Desired for Option<T> {
    fn describe(self, scope: &mut Scope<'_>) -> Result<()> {
        if let Some(node) = self { node.describe(scope)?; }
        Ok(())
    }
}
impl<R: Resource, I: ResolveInputs<Resolved = R::Inputs>> Desired for Node<R,I> {
    fn describe(self, scope: &mut Scope<'_>) -> Result<()> {
        let inputs = self.inputs.resolve(scope)?;
        let start_after = self.start.into_iter().map(|s| s.resolve(scope)).collect::<Result<Vec<_>>>()?;
        let retire_after = self.retire.into_iter().map(|s| s.resolve(scope)).collect::<Result<Vec<_>>>()?;
        scope.resource_ordered::<R>(self.slot.name, self.props, inputs, Lifecycle { start_after, retire_after })?;
        Ok(())
    }
}
macro_rules! desired_tuple {
    ($($t:ident:$i:tt),+) => {
        impl<$($t: Desired),+> Desired for ($($t,)+) {
            fn describe(self, scope: &mut Scope<'_>) -> Result<()> {
                $(self.$i.describe(scope)?;)+
                Ok(())
            }
        }
    };
}
desired_tuple!(A:0,B:1);
desired_tuple!(A:0,B:1,C:2);
desired_tuple!(A:0,B:1,C:2,D:3);
desired_tuple!(A:0,B:1,C:2,D:3,E:4);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10,L:11);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10,L:11,M:12);
desired_tuple!(A:0,B:1,C:2,D:3,E:4,F:5,G:6,H:7,I:8,J:9,K:10,L:11,M:12,N:13);

impl Scope<'_> {
    pub fn declare(&mut self, desired: impl Desired) -> Result<()> { desired.describe(self) }
}
impl<O, F: Fn(&mut Scope<'_>) -> Result<O>> App<F,O> {
    /// Lookup a committed root slot. Components can return ordinary Ref values
    /// when a caller needs access to a resource in a nested scope.
    pub fn run_slot<R: Task>(&mut self, slot: Slot<R>) -> Result<R::Output> {
        let reference: Ref<R> = Ref { key: Key { app:self.id, path: Rc::from(""), lineage: Rc::new(vec![]) }.child(slot.name)?,
            marker: PhantomData };
        self.run_task(&reference)
    }
    pub fn get_slot<R: Resource>(&self, slot: Slot<R>) -> Result<&R> {
        self.get(&Ref { key: Key { app:self.id, path: Rc::from(""), lineage: Rc::new(vec![]) }.child(slot.name)?,
            marker: PhantomData })
    }
}
