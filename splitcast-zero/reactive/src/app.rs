//! Reactive state, scoped components, and the application event boundary.
use crate::{Error, Result, Key, Ref, Resource, Runtime, Status, Task, Inputs, Stamp, Completion};
use crate::graph::{Graph, Plan, Lifecycle, OrderRef, Spec};
use std::{any::{Any, TypeId}, cell::{Cell, RefCell}, collections::{BTreeMap, BTreeSet},
    marker::PhantomData, rc::Rc};

/// State is independent of any resource type. Versions drive render invalidation.
pub struct State<T> { value: Rc<RefCell<T>>, version: Rc<Cell<u64>> }
impl<T> PartialEq for State<T> {
    fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.value, &other.value) }
}
impl<T> Eq for State<T> {}
impl<T> Clone for State<T> {
    fn clone(&self) -> Self { Self { value: self.value.clone(), version: self.version.clone() } }
}
impl<T: Clone + Eq + 'static> State<T> {
    pub fn new(value: T) -> Self {
        Self { value: Rc::new(RefCell::new(value)), version: Rc::new(Cell::new(0)) }
    }
    pub fn get(&self) -> T { self.value.borrow().clone() }
    pub fn set(&self, value: T) -> bool {
        let mut old = self.value.borrow_mut();
        if *old == value { return false; }
        let next = self.version.get().checked_add(1).expect("state version overflow");
        *old = value;
        self.version.set(next);
        true
    }
}
#[derive(Clone)]
struct Watch { version: Rc<Cell<u64>>, observed: u64 }
type StateStore = BTreeMap<Key, Rc<dyn Any>>;
type ComponentStore = BTreeMap<Key, Rc<CachedComponent>>;
struct CachedComponent {
    props: Box<dyn Any>, output: Box<dyn Any>, graph: Graph,
    watches: Vec<Watch>, states: BTreeSet<Key>, children: BTreeSet<Key>,
}

/// A component is a pure function of props and observed state, with a typed output.
pub trait Component: 'static {
    type Props: Clone + Eq + 'static;
    type Output: Clone + 'static;
    fn render(scope: &mut Scope<'_>, props: Self::Props) -> Result<Self::Output>;
}

/// Component evaluation builds declarations and records reactive reads.
/// Components have stable scoped keys; no host operation is executed here.
pub struct Scope<'a> {
    pub(super) path: Key, graph: &'a mut Graph, watches: &'a mut Vec<Watch>,
    states: &'a mut StateStore, seen_states: &'a mut BTreeSet<Key>,
    components: &'a mut ComponentStore, seen_components: &'a mut BTreeSet<Key>,
}
impl Scope<'_> {
    pub fn read<T: Clone + Eq + 'static>(&mut self, state: &State<T>) -> T {
        self.watches.push(Watch { version: state.version.clone(), observed: state.version.get() });
        state.get()
    }
    pub fn state<T: Clone + Eq + 'static>(&mut self, name: &str, initial: impl FnOnce() -> T) -> Result<State<T>> {
        let key = self.path.child(name)?;
        if !self.seen_states.insert(key.clone()) { return Err(Error::new(format!("duplicate state {key}"))); }
        let state = self.states.entry(key.clone()).or_insert_with(|| Rc::new(State::new(initial())));
        state.downcast_ref::<State<T>>().cloned()
            .ok_or_else(|| Error::new(format!("state type changed: {key}")))
    }
    fn occupy(&mut self, name: &str) -> Result<Key> {
        let key = self.path.child(name)?;
        if !self.graph.occupied.insert(key.clone()) { return Err(Error::new(format!("duplicate key {key}"))); }
        Ok(key)
    }
    pub fn component<C: Component>(&mut self, name: &str, props: C::Props) -> Result<C::Output> {
        let mut path = self.occupy(name)?;
        Rc::make_mut(&mut path.lineage).push(TypeId::of::<C>());
        self.seen_components.insert(path.clone());
        let cached = self.components.get(&path).cloned();
        if let Some(cached) = cached {
            if cached.props.downcast_ref::<C::Props>() == Some(&props)
                && cached.watches.iter().all(|w| w.version.get() == w.observed) {
                self.graph.merge(&cached.graph)?;
                self.watches.extend(cached.watches.iter().cloned());
                self.seen_states.extend(cached.states.iter().cloned());
                self.seen_components.extend(cached.children.iter().cloned());
                return cached.output.downcast_ref::<C::Output>().cloned()
                    .ok_or_else(|| Error::new("component cache type mismatch"));
            }
        }
        let mut graph = Graph::default();
        let mut watches = vec![];
        let mut states = BTreeSet::new();
        let mut children = BTreeSet::new();
        let output = C::render(&mut Scope { path: path.clone(), graph: &mut graph,
            watches: &mut watches, states: self.states, seen_states: &mut states,
            components: self.components, seen_components: &mut children }, props.clone())?;
        self.graph.merge(&graph)?;
        self.watches.extend(watches.iter().cloned());
        self.seen_states.extend(states.iter().cloned());
        self.seen_components.extend(children.iter().cloned());
        self.components.insert(path, Rc::new(CachedComponent {
            props: Box::new(props), output: Box::new(output.clone()), graph, watches, states, children,
        }));
        Ok(output)
    }
    /// Forward references are allowed; graph validation rejects missing/wrong/cyclic bindings.
    pub fn reference<R: Resource>(&self, name: &str) -> Result<Ref<R>> {
        Ok(Ref { key: self.path.child(name)?, marker: PhantomData })
    }
    pub fn resource<R: Resource>(&mut self, name: &str, props: R::Props, inputs: R::Inputs) -> Result<Ref<R>> {
        self.resource_ordered::<R>(name, props, inputs, Lifecycle::default())
    }
    pub(super) fn resource_ordered<R: Resource>(&mut self, name: &str, props: R::Props, inputs: R::Inputs, lifecycle: Lifecycle) -> Result<Ref<R>> {
        let key = self.occupy(name)?;
        let deps = inputs.dependencies();
        // Validation, admission and fault retention must see the same claim.
        let exclusive = crate::resource::host_call(|| Ok(R::exclusive(&props)))?;
        self.graph.add_order(key.clone(), TypeId::of::<R>(), lifecycle)?;
        self.graph.nodes.insert(key.clone(), Rc::new(Spec::<R> { props, inputs, deps, exclusive }));
        Ok(Ref { key, marker: PhantomData })
    }
    /// Product or component policy: a target must not begin a new physical
    /// operation until a predecessor's desired generation is published.
    /// Unlike Inputs this does not borrow or invalidate a native owner.
    pub fn require_ready<A: Resource, B: Resource>(&mut self, target: &Ref<A>, predecessor: &Ref<B>) -> Result<()> {
        self.graph.add_order(target.key.clone(), TypeId::of::<A>(), Lifecycle {
            start_after: vec![OrderRef { key: predecessor.key.clone(), kind: TypeId::of::<B>() }],
            retire_after: vec![],
        })
    }

    /// When both owners are removed, a predecessor must have supplied its
    /// retirement proof before the target retires. No implicit deletion of
    /// a retained predecessor, no native handle access.
    pub fn require_retired<A: Resource, B: Resource>(&mut self, target: &Ref<A>, predecessor: &Ref<B>) -> Result<()> {
        self.graph.add_order(target.key.clone(), TypeId::of::<A>(), Lifecycle {
            start_after: vec![],
            retire_after: vec![OrderRef { key: predecessor.key.clone(), kind: TypeId::of::<B>() }],
        })
    }

}

/// Event-loop integration: set/dispatch renders and commits, flush polls pending retirement.
/// A clean flush with unchanged observed versions does not evaluate components.
pub struct App<F, O> {
    pub(super) id: u64, render: F, runtime: Runtime, desired: Option<Graph>, plan: Plan, output: Option<O>, watches: Vec<Watch>,
    states: StateStore, components: ComponentStore, pending: bool, closed: bool, renders: u64, validations: u64, commits: u64,
}
impl<O, F: Fn(&mut Scope<'_>) -> Result<O>> App<F, O> {
    pub fn new(render: F) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut current = NEXT.load(Ordering::Relaxed);
        let id = loop {
            let next = current.checked_add(1).expect("application identity overflow");
            match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(id) => break id,
                Err(observed) => current = observed,
            }
        };
        Self { id, render, runtime: Runtime::new(), desired: None, plan: Plan::default(), output: None, watches: vec![], states: BTreeMap::new(), components: BTreeMap::new(),
            pending: false, closed: false, renders: 0, validations: 0, commits: 0 }
    }
    pub fn runtime(&self) -> &Runtime { &self.runtime }
    pub fn output(&self) -> Option<&O> { self.output.as_ref() }
    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> { self.runtime.get(reference) }
    pub fn run_task<R: Task>(&mut self, reference: &Ref<R>) -> Result<R::Output> {
        if self.closed || self.desired.is_none()
            || self.watches.iter().any(|w| w.version.get() != w.observed) {
            return Err(Error::new("task requires a committed desired state"));
        }
        self.runtime.run_task(reference)
    }
    pub fn render_count(&self) -> u64 { self.renders }
    pub fn validation_count(&self) -> u64 { self.validations }
    pub fn commit_count(&self) -> u64 { self.commits }
    pub fn set<T: Clone + Eq + 'static>(&mut self, state: &State<T>, value: T) -> Result<Status> {
        state.set(value);
        self.settle(64)
    }
    pub fn dispatch(&mut self, event: impl FnOnce()) -> Result<Status> {
        event();
        self.settle(64)
    }
    pub fn flush(&mut self) -> Result<Status> {
        self.runtime.events.clear();
        if self.closed { return Err(Error::new("app closed")); }
        let dirty = self.desired.is_none() || self.watches.iter().any(|w| w.version.get() != w.observed);
        let mut changed = false;
        let mut delta = None;
        if dirty {
            let mut graph = Graph::default();
            let mut watches = vec![];
            let mut seen = BTreeSet::new();
            let mut states = self.states.clone();
            let mut components = self.components.clone();
            let mut seen_components = BTreeSet::new();
            let output = (self.render)(&mut Scope { path: Key { app: self.id, path: Rc::from(""), lineage: Rc::new(vec![]) }, graph: &mut graph,
                watches: &mut watches, states: &mut states, seen_states: &mut seen,
                components: &mut components, seen_components: &mut seen_components })?;
            graph.normalize();
            // Crossing the empty graph changes every declaration. No index
            // or list of individual changes is needed in that case.
            delta = self.desired.as_ref()
                .filter(|old| old.nodes.is_empty() == graph.nodes.is_empty())
                .map(|old| graph.compare(old));
            let topology = delta.as_ref().is_none_or(|d| d.topology);
            if topology {
                self.plan = graph.order()?;
                self.validations += 1;
            }
            changed = topology || delta.as_ref().is_some_and(|d| !d.keys.is_empty());
            states.retain(|k,_| seen.contains(k));
            self.states = states;
            components.retain(|k,_| seen_components.contains(k));
            self.components = components;
            self.output = Some(output);
            if changed { self.desired = Some(graph); }
            self.watches = watches;
            self.renders += 1;
        }
        if !changed && !self.pending {
            self.runtime.events.clear();
            return self.runtime.fault().cloned().map_or(Ok(Status::Stable), Err);
        }
        // A pending physical transition can require work even when all
        // declarations are equal. Only settled snapshots support a delta.
        if self.pending { delta = None; }
        self.pending = true;
        self.commits += 1;
        let status = self.runtime.reconcile(self.desired.as_ref().expect("rendered graph"), &self.plan, changed, delta.as_ref())?;
        self.pending = matches!(status, Status::Pending(_));
        Ok(status)
    }
    /// Observe mounted hosts at an external control-plane event boundary.
    /// This never creates a hidden background thread.
    pub fn poll(&mut self) -> Result<Status> {
        if self.closed { return Err(Error::new("app closed")); }
        if self.runtime.observe()? { self.pending = true; }
        self.settle(64)
    }
    /// A queued observation can never act on a replacement generation or
    /// on a newer committed revision. The host must observe actual state;
    /// this notification is not a native completion certificate.
    pub fn observe_at(&mut self, stamp: &Stamp) -> Result<Option<Status>> {
        if self.closed || self.watches.iter().any(|w| w.version.get() != w.observed) {
            return Ok(None);
        }
        match self.runtime.observe_at(stamp)? {
            None => Ok(None),
            Some(changed) => {
                self.pending |= changed;
                self.settle(64).map(Some)
            }
        }
    }

    /// Deliver native evidence even after shutdown was requested. The
    /// caller chooses the next settle/shutdown event; no hidden executor.
    pub fn complete(&mut self, completion: Completion) -> Result<bool> {
        let accepted = self.runtime.complete(completion)?;
        self.pending |= accepted;
        Ok(accepted)
    }

    /// Commit to a fixed point when host observations invalidate the render.
    /// Pending retirement yields to the caller, never spins. The bound detects
    /// an oscillating host/declaration feedback loop.
    pub fn settle(&mut self, max_rounds: usize) -> Result<Status> {
        for _ in 0..max_rounds {
            let status = self.flush()?;
            if matches!(status, Status::Pending(_)) { return Ok(status); }
            if !self.watches.iter().any(|w| w.version.get() != w.observed) {
                return Ok(Status::Stable);
            }
        }
        Err(Error::new("reactive graph did not converge within commit budget"))
    }

    pub fn shutdown(&mut self) -> Result<Status> {
        self.closed = true;
        self.runtime.shutdown()
    }
}

#[cfg(test)]
mod differential;
