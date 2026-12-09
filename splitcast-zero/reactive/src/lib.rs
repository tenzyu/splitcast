//! A retained, single-threaded, domain-independent resource reconciler.
//! Rendering is effect-free; only commit invokes host operations.
#![forbid(unsafe_code)]
use std::{
    any::{Any, TypeId}, cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    fmt, marker::PhantomData, rc::Rc,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);
impl Error {
    pub fn new(message: impl Into<String>) -> Self { Self(message.into()) }
}
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
}
impl std::error::Error for Error {}
impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self { Self::new(e.to_string()) }
}
pub type Result<T> = std::result::Result<T, Error>;

mod desired;
pub use desired::{Desired, Slot, Node, ResolveInputs, Consumed, Identified};

#[derive(Clone, Debug, PartialEq, Eq)]
struct OrderRef { key: Key, kind: TypeId }
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Lifecycle { start_after: Vec<OrderRef>, retire_after: Vec<OrderRef> }


#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key { app: u64, path: Rc<str>, lineage: Rc<Vec<TypeId>> }
impl Key {
    fn child(&self, name: &str) -> Result<Self> {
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
pub struct Ref<R: Resource> { key: Key, marker: PhantomData<fn() -> R> }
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
enum Edge { Strict, Identity, Consume }
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dependency { key: Key, kind: TypeId, edge: Edge }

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
    fn ready(&mut self, _access: &Access<'_>) -> Result<Readiness> { Ok(Readiness::Ready) }
    fn observe(&self, _access: &Access<'_>) -> Result<Health> { Ok(Health::Current) }
    fn change(_old: &Self::Props, _new: &Self::Props) -> Change { Change::Replace }
    fn update(&mut self, _props: &Self::Props, _inputs: &Self::Inputs, _access: &Access<'_>) -> Result<()> {
        Err(Error::new("host selected Update without implementing update"))
    }
    fn retire(&mut self, access: &Access<'_>) -> Result<Retirement>;
}

trait Host {
    fn any(&self) -> &dyn Any;
    fn any_mut(&mut self) -> &mut dyn Any;
    fn ready(&mut self, access: &Access<'_>) -> Result<Readiness>;
    fn observe(&self, access: &Access<'_>) -> Result<Health>;
    fn retire(&mut self, access: &Access<'_>) -> Result<Retirement>;
}
impl<R: Resource> Host for R {
    fn any(&self) -> &dyn Any { self }
    fn any_mut(&mut self) -> &mut dyn Any { self }
    fn ready(&mut self, access: &Access<'_>) -> Result<Readiness> { Resource::ready(self, access) }
    fn observe(&self, access: &Access<'_>) -> Result<Health> { Resource::observe(self, access) }
    fn retire(&mut self, access: &Access<'_>) -> Result<Retirement> {
        Resource::retire(self, access)
    }
}

struct Mounted {
    kind: TypeId,
    props: Box<dyn Any>,
    inputs: Box<dyn Any>,
    deps: Vec<Dependency>,
    host: Box<dyn Host>,
    retiring: bool,
    ready: bool,
    claimed: bool,
    retire_after: Vec<OrderRef>,
}
type MountedGraph = BTreeMap<Key, Mounted>;

fn host_call<T>(call: impl FnOnce() -> Result<T>) -> Result<T> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(call))
        .map_err(|_| Error::new("host callback panicked"))?
}

/// Only declared, mounted dependencies are accessible to host callbacks.
pub struct Access<'a> { mounted: &'a MountedGraph, allowed: &'a [Dependency], mounting: bool }
impl Access<'_> {
    pub fn take<R: AffineResource>(&self, input: &Consume<R>) -> Result<R::Payload> {
        if !self.mounting || !self.allowed.iter().any(|d| d.key == input.0.key && d.kind == TypeId::of::<R>() && d.edge == Edge::Consume) {
            return Err(Error::new("undeclared affine consumption"));
        }
        self.get(input.reference())?.transfer().take()
    }

    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> {
        let kind = TypeId::of::<R>();
        if !self.allowed.iter().any(|d| d.key == reference.key && d.kind == kind) {
            return Err(Error::new(format!("undeclared dependency {}", reference.key)));
        }
        let node = self.mounted.get(&reference.key)
            .filter(|n| !n.retiring && n.ready)
            .ok_or_else(|| Error::new(format!("dependency unavailable: {}", reference.key)))?;
        node.host.any().downcast_ref::<R>()
            .ok_or_else(|| Error::new(format!("wrong dependency type: {}", reference.key)))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Diff { Keep, Update, Replace }
trait Declaration {
    fn kind(&self) -> TypeId;
    fn deps(&self) -> &[Dependency];
    fn lifecycle(&self) -> &Lifecycle;
    fn diff(&self, old: &Mounted) -> Diff;
    fn mount(&self, graph: &MountedGraph) -> Result<Mounted>;
    fn update(&self, old: &mut Mounted, graph: &MountedGraph) -> Result<()>;
}
struct Spec<R: Resource> { props: R::Props, inputs: R::Inputs, deps: Vec<Dependency>, lifecycle: Lifecycle }
impl<R: Resource> Declaration for Spec<R> {
    fn kind(&self) -> TypeId { TypeId::of::<R>() }
    fn deps(&self) -> &[Dependency] { &self.deps }
    fn lifecycle(&self) -> &Lifecycle { &self.lifecycle }
    fn diff(&self, old: &Mounted) -> Diff {
        if old.retiring || old.kind != self.kind() { return Diff::Replace; }
        if old.inputs.downcast_ref::<R::Inputs>() != Some(&self.inputs) || old.deps != self.deps {
            return Diff::Replace;
        }
        let previous = old.props.downcast_ref::<R::Props>().expect("internal type invariant");
        if previous == &self.props { Diff::Keep } else if !old.ready { Diff::Replace } else {
            match R::change(previous, &self.props) {
                Change::Update => Diff::Update, Change::Replace => Diff::Replace,
            }
        }
    }
    fn mount(&self, graph: &MountedGraph) -> Result<Mounted> {
        // Clone declarative data before acquiring the native handle.
        let props = Box::new(self.props.clone());
        let inputs = Box::new(self.inputs.clone());
        let deps = self.deps.clone();
        let retire_after = self.lifecycle.retire_after.clone();
        let host = R::mount(&self.props, &self.inputs, &Access { mounted: graph, allowed: &self.deps, mounting: true })?;
        Ok(Mounted { kind: self.kind(), props, inputs, deps,
            host: Box::new(host), retiring: false, ready: false, claimed: false, retire_after })
    }
    fn update(&self, old: &mut Mounted, graph: &MountedGraph) -> Result<()> {
        let props = Box::new(self.props.clone());
        let host = old.host.any_mut().downcast_mut::<R>().expect("internal type invariant");
        R::update(host, &self.props, &self.inputs, &Access { mounted: graph, allowed: &self.deps, mounting: false })?;
        old.props = props;
        Ok(())
    }
}

#[derive(Default, Clone)]
struct Graph { nodes: BTreeMap<Key, Rc<dyn Declaration>>, occupied: BTreeSet<Key> }
impl Graph {
    fn merge(&mut self, child: &Graph) -> Result<()> {
        if child.occupied.iter().any(|key| self.occupied.contains(key)) {
            return Err(Error::new("duplicate component subtree identity"));
        }
        self.occupied.extend(child.occupied.iter().cloned());
        self.nodes.extend(child.nodes.iter().map(|(k,n)| (k.clone(), n.clone())));
        Ok(())
    }
    fn order(&self) -> Result<Vec<Key>> {
        let mut claims = BTreeSet::new();
        for (key, node) in &self.nodes {
            for d in node.deps() {
                if d.edge == Edge::Consume && !claims.insert(d.key.clone()) {
                    return Err(Error::new(format!("multiple affine consumers of {}", d.key)));
                }
                let target = self.nodes.get(&d.key)
                    .ok_or_else(|| Error::new(format!("{key}: missing dependency {}", d.key)))?;
                if target.kind() != d.kind {
                    return Err(Error::new(format!("{key}: wrong dependency type {}", d.key)));
                }
            }
            for d in node.lifecycle().start_after.iter().chain(&node.lifecycle().retire_after) {
                let target = self.nodes.get(&d.key)
                    .ok_or_else(|| Error::new(format!("{key}: missing lifecycle predecessor {}", d.key)))?;
                if target.kind() != d.kind {
                    return Err(Error::new(format!("{key}: wrong lifecycle predecessor type {}", d.key)));
                }
            }
        }
        let order = topo(self.nodes.iter().map(|(k,n)| (k.clone(),
            n.deps().iter().map(|d| d.key.clone())
                .chain(n.lifecycle().start_after.iter().map(|d| d.key.clone())).collect())).collect())?;
        if self.nodes.values().any(|n| !n.lifecycle().retire_after.is_empty()) {
            topo(retirement_edges(self.nodes.iter().map(|(k,n)|
                (k, n.deps(), n.lifecycle().retire_after.as_slice()))))
                .map_err(|e| Error::new(format!("retirement graph: {e}")))?;
        }
        Ok(order)
    }
}

/// Invert only real native dependencies. Explicit retirement constraints are
/// already in retirement direction. Missing hosts are normal after partial
/// startup; the induced subgraph contains only the actual owners.
fn retirement_edges<'a>(nodes: impl Iterator<Item=(&'a Key, &'a [Dependency], &'a [OrderRef])>)
    -> BTreeMap<Key, Vec<Key>> {
    let nodes: Vec<_> = nodes.collect();
    let mut edges: BTreeMap<Key, Vec<Key>> = nodes.iter().map(|(k,_,_)| ((*k).clone(), vec![])).collect();
    for (key, deps, after) in nodes {
        for dep in deps {
            if let Some(predecessors) = edges.get_mut(&dep.key) { predecessors.push(key.clone()); }
        }
        let present: Vec<_> = after.iter().filter(|d| edges.contains_key(&d.key)).map(|d| d.key.clone()).collect();
        edges.get_mut(key).expect("retirement node").extend(present);
    }
    edges
}

fn topo(edges: BTreeMap<Key, Vec<Key>>) -> Result<Vec<Key>> {
    let mut indegree = BTreeMap::new();
    let mut outgoing: BTreeMap<Key, Vec<Key>> = BTreeMap::new();
    for (k, deps) in &edges {
        let unique: BTreeSet<_> = deps.iter().cloned().collect();
        indegree.insert(k.clone(), unique.len());
        for dep in unique {
            if !edges.contains_key(&dep) { return Err(Error::new(format!("missing edge {dep}"))); }
            outgoing.entry(dep).or_default().push(k.clone());
        }
    }
    let mut ready: BTreeSet<_> = indegree.iter().filter(|(_,n)| **n == 0).map(|(k,_)| k.clone()).collect();
    let mut order = Vec::with_capacity(edges.len());
    while let Some(k) = ready.pop_first() {
        if let Some(children) = outgoing.get(&k) {
            for child in children {
                let n = indegree.get_mut(child).expect("known child");
                *n -= 1;
                if *n == 0 { ready.insert(child.clone()); }
            }
        }
        order.push(k);
    }
    if order.len() != edges.len() { return Err(Error::new("resource dependency cycle")); }
    Ok(order)
}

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
    path: Key, graph: &'a mut Graph, watches: &'a mut Vec<Watch>,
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
    fn resource_ordered<R: Resource>(&mut self, name: &str, props: R::Props, inputs: R::Inputs, lifecycle: Lifecycle) -> Result<Ref<R>> {
        let key = self.occupy(name)?;
        let deps = inputs.dependencies();
        self.graph.nodes.insert(key.clone(), Rc::new(Spec::<R> { props, inputs, deps, lifecycle }));
        Ok(Ref { key, marker: PhantomData })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status { Stable, Pending(Key) }
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event { Mount(Key), Update(Key), Retire(Key), Pending(Key), Ready(Key) }

/// Owns live resources, not merely the last desired graph.
/// Explicit shutdown is required. An uncertified handle is quarantined on Drop.
#[must_use]
#[derive(Default)]
pub struct Runtime {
    mounted: MountedGraph,
    mounted_order: Vec<Key>,
    fault: Option<Error>,
    settled: bool,
    events: Vec<Event>,
    stale: BTreeSet<Key>,
}
impl Runtime {
    pub fn new() -> Self { Self::default() }
    pub fn events(&self) -> &[Event] { &self.events }
    pub fn mounted_len(&self) -> usize { self.mounted.len() }
    pub fn fault(&self) -> Option<&Error> { self.fault.as_ref() }
    fn order(&self) -> Vec<Key> { self.mounted_order.clone() }
    fn retirement_edges(&self) -> BTreeMap<Key, Vec<Key>> {
        retirement_edges(self.mounted.iter().map(|(k,n)| (k, n.deps.as_slice(), n.retire_after.as_slice())))
    }
    fn retirement_order(&self) -> Result<Vec<Key>> {
        if self.mounted.values().all(|n| n.retire_after.is_empty()) {
            return Ok(self.mounted_order.iter().rev().cloned().collect());
        }
        topo(self.retirement_edges())
    }
    fn fail<T>(&mut self, operation: &str, key: &Key, error: Error) -> Result<T> {
        let error = Error::new(format!("{operation} {key}: {error}"));
        self.fault = Some(error.clone());
        self.settled = false;
        Err(error)
    }
    fn retire(&mut self, key: &Key) -> Result<Status> {
        let mut old = self.mounted.remove(key).expect("mounted node");
        old.retiring = true;
        let result = host_call(|| old.host.retire(&Access { mounted: &self.mounted, allowed: &old.deps, mounting: false }));
        match result {
            Ok(Retirement::Ready) => {
                self.stale.remove(key);
                self.mounted_order.retain(|k| k != key);
                if let Err(e) = host_call(|| { drop(old); Ok(()) }) { return self.fail("drop", key, e); }
                self.events.push(Event::Retire(key.clone()));
                Ok(Status::Stable)
            }
            Ok(Retirement::Pending) => {
                self.mounted.insert(key.clone(), old);
                self.events.push(Event::Pending(key.clone()));
                Ok(Status::Pending(key.clone()))
            }
            Err(e) => {
                self.mounted.insert(key.clone(), old);
                self.fail("retire", key, e)
            }
        }
    }
    fn reconcile(&mut self, graph: &Graph, desired_order: &[Key]) -> Result<Status> {
        if let Some(e) = &self.fault { return Err(e.clone()); }
        self.events.clear();
        let old_order = self.order();
        let mut changes = BTreeMap::new();
        for key in &old_order {
            let old = &self.mounted[key];
            let change = if self.stale.contains(key) { Diff::Replace } else {
                match graph.nodes.get(key) {
                    Some(new) => host_call(|| Ok(new.diff(old)))?,
                    None => Diff::Replace,
                }
            };
            changes.insert(key.clone(), change);
        }
        // Solve monotone invalidation closure. A new consumer of an already
        // reserved payload needs a fresh producer generation. Merely removing
        // a consumer does not retire its producer (draining may need it).
        // Each old node can be upgraded to Replace at most once.
        loop {
            let mut changed = false;
            for key in &old_order {
                if changes[key] == Diff::Replace { continue; }
                if self.mounted[key].deps.iter().any(|d| {
                    match changes.get(&d.key) {
                        Some(Diff::Keep) => false,
                        Some(Diff::Update) => d.edge == Edge::Strict,
                        _ => true,
                    }
                }) {
                    changes.insert(key.clone(), Diff::Replace);
                }
            }
            for (key, spec) in &graph.nodes {
                if matches!(changes.get(key), Some(Diff::Keep | Diff::Update)) { continue; }
                for d in spec.deps() {
                    if d.edge == Edge::Consume
                        && self.mounted.get(&d.key).is_some_and(|n| n.claimed)
                        && changes.get(&d.key) != Some(&Diff::Replace) {
                        changes.insert(d.key.clone(), Diff::Replace);
                        changed = true;
                    }
                }
            }
            if !changed { break; }
        }
        // No dependent is retired after its dependency, and no new mount occurs during draining.
        self.settled = false;
        if changes.values().any(|change| *change == Diff::Replace) {
            for key in self.retirement_order()? {
                if changes[&key] == Diff::Replace {
                    if let Status::Pending(k) = self.retire(&key)? { return Ok(Status::Pending(k)); }
                }
            }
        }
        // Ordering policy is not physical identity. Once the old removal
        // phase is complete, retained nodes form an induced subgraph of the
        // validated desired graph. Adopt new ordering without recreating them.
        for (key, node) in &mut self.mounted {
            let after = &graph.nodes[key].lifecycle().retire_after;
            if node.retire_after != *after { node.retire_after = after.clone(); }
        }
        for key in desired_order.iter().cloned() {
            let spec = &graph.nodes[&key];
            if self.mounted.contains_key(&key) {
                let change = changes[&key];
                debug_assert!(change != Diff::Replace);
                if change == Diff::Update {
                    let mut old = self.mounted.remove(&key).expect("mounted node");
                    let result = host_call(|| spec.update(&mut old, &self.mounted));
                    self.mounted.insert(key.clone(), old);
                    if let Err(e) = result { return self.fail("update", &key, e); }
                    self.events.push(Event::Update(key.clone()));
                }
            } else {
                for d in spec.deps().iter().filter(|d| d.edge == Edge::Consume) {
                    let producer = self.mounted.get_mut(&d.key).expect("validated dependency mounted");
                    if producer.claimed { return self.fail("mount", &key, Error::new("affine generation already reserved")); }
                    producer.claimed = true;
                }
                match host_call(|| spec.mount(&self.mounted)) {
                    Ok(new) => {
                        self.mounted.insert(key.clone(), new);
                        self.mounted_order.push(key.clone());
                        self.events.push(Event::Mount(key.clone()));
                    }
                    Err(e) => return self.fail("mount", &key, e),
                }
            }
            if !self.mounted[&key].ready {
                let mut node = self.mounted.remove(&key).expect("mounted node");
                let ready = host_call(|| node.host.ready(&Access { mounted: &self.mounted, allowed: &node.deps, mounting: false }));
                if matches!(ready, Ok(Readiness::Ready)) { node.ready = true; }
                self.mounted.insert(key.clone(), node);
                match ready {
                    Ok(Readiness::Ready) => self.events.push(Event::Ready(key)),
                    Ok(Readiness::Pending) => {
                        self.events.push(Event::Pending(key.clone()));
                        return Ok(Status::Pending(key));
                    }
                    Err(e) => return self.fail("readiness", &key, e),
                }
            }
        }
        self.stale.clear();
        self.settled = true;
        Ok(Status::Stable)
    }
    /// Explicit health observation at a control-plane event boundary.
    /// Stale resources are replaced by the normal reconciliation algorithm.
    fn observe(&mut self) -> Result<bool> {
        if let Some(e) = &self.fault { return Err(e.clone()); }
        if !self.settled { return Ok(false); }
        let mut invalid = self.stale.clone();
        for key in self.order() {
            let node = &self.mounted[&key];
            if node.deps.iter().any(|d| invalid.contains(&d.key)) {
                invalid.insert(key);
                continue;
            }
            let result = host_call(|| node.host.observe(&Access { mounted: &self.mounted, allowed: &node.deps, mounting: false }));
            match result {
                Ok(Health::Current) => {},
                Ok(Health::Replace) => { invalid.insert(key.clone()); self.stale.insert(key); },
                Err(e) => return self.fail("observe", &key, e),
            }
        }
        Ok(!self.stale.is_empty())
    }
    /// Shutdown is explicit and retryable, including after host faults.
    pub fn shutdown(&mut self) -> Result<Status> {
        self.settled = false;
        self.events.clear();
        // Snapshot the actual retirement DAG. Propagate failures along
        // both native ownership and explicit retirement order, even if a
        // destructor panics after its host was removed from the map.
        let edges = self.retirement_edges();
        let order = self.retirement_order()?;
        let mut blocked = BTreeSet::new();
        let mut pending = None;
        let mut error = None;
        for key in &order {
            let failed = if blocked.contains(key) { true } else {
                match self.retire(key) {
                    Ok(Status::Stable) => false,
                    Ok(Status::Pending(k)) => { pending.get_or_insert(k); true },
                    Err(e) => { error.get_or_insert(e); true },
                }
            };
            if failed {
                blocked.extend(edges.iter().filter(|(_, predecessors)| predecessors.contains(key)).map(|(k,_)| k.clone()));
            }
        }
        if let Some(e) = error { return Err(e); }
        if let Some(k) = pending { return Ok(Status::Pending(k)); }
        self.fault = None;
        self.stale.clear();
        Ok(Status::Stable)
    }
    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> {
        if !self.settled { return Err(Error::new("runtime is not settled")); }
        self.mounted.get(&reference.key).and_then(|n| n.host.any().downcast_ref::<R>())
            .ok_or_else(|| Error::new(format!("resource unavailable {}", reference.key)))
    }
    pub fn get_mut<R: Resource>(&mut self, reference: &Ref<R>) -> Result<&mut R> {
        if !self.settled { return Err(Error::new("runtime is not settled")); }
        self.mounted.get_mut(&reference.key).and_then(|n| n.host.any_mut().downcast_mut::<R>())
            .ok_or_else(|| Error::new(format!("resource unavailable {}", reference.key)))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        // Generic Drop cannot establish a host-specific completion proof.
        // Explicit shutdown is the only path that destroys a live host.
        for (_, node) in std::mem::take(&mut self.mounted) { std::mem::forget(node); }
    }
}

/// Event-loop integration: set/dispatch renders and commits, flush polls pending retirement.
/// A clean flush with unchanged observed versions does not evaluate components.
pub struct App<F, O> {
    id: u64, render: F, runtime: Runtime, desired: Option<Graph>, desired_order: Vec<Key>, output: Option<O>, watches: Vec<Watch>,
    states: StateStore, components: ComponentStore, pending: bool, closed: bool, renders: u64,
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
        Self { id, render, runtime: Runtime::new(), desired: None, desired_order: vec![], output: None, watches: vec![], states: BTreeMap::new(), components: BTreeMap::new(),
            pending: false, closed: false, renders: 0 }
    }
    pub fn runtime(&self) -> &Runtime { &self.runtime }
    pub fn output(&self) -> Option<&O> { self.output.as_ref() }
    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> { self.runtime.get(reference) }
    pub fn get_mut<R: Resource>(&mut self, reference: &Ref<R>) -> Result<&mut R> { self.runtime.get_mut(reference) }
    pub fn render_count(&self) -> u64 { self.renders }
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
        if let Some(e) = self.runtime.fault() { return Err(e.clone()); }
        let dirty = self.desired.is_none() || self.watches.iter().any(|w| w.version.get() != w.observed);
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
            let order = graph.order()?;
            states.retain(|k,_| seen.contains(k));
            self.states = states;
            components.retain(|k,_| seen_components.contains(k));
            self.components = components;
            self.output = Some(output);
            self.desired = Some(graph);
            self.desired_order = order;
            self.watches = watches;
            self.renders += 1;
        }
        if !dirty && !self.pending {
            self.runtime.events.clear();
            return Ok(Status::Stable);
        }
        self.pending = true;
        let status = self.runtime.reconcile(self.desired.as_ref().expect("rendered graph"), &self.desired_order)?;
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
