//! Reactive state, scoped components, and the application event boundary.
use crate::graph::{Graph, Lifecycle, OrderRef, Plan, Spec};
use crate::{Completion, Error, Inputs, Key, Ref, Resource, Result, Runtime, Stamp, Status, Task};
use std::{
    any::{Any, TypeId},
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    marker::PhantomData,
    rc::Rc,
};

mod tracking;
use crate::graph::Delta;
pub use tracking::State;
use tracking::{Batch, Observer, Queue, track};

type StateStore = BTreeMap<Key, Rc<dyn Any>>;
type ComponentStore = BTreeMap<Key, Rc<CachedComponent>>;
#[derive(Clone)]
struct CachedComponent {
    props: Rc<dyn Any>,
    output: Rc<dyn Any>,
    graph: Graph,
    parent: Key,
    _observer: Rc<Observer>,
    evaluate: Render,
    equal: Option<Equal>,
    states: BTreeSet<Key>,
    children: BTreeSet<Key>,
}

/// A component is a pure function of props and observed state, with a typed output.
pub trait Component: 'static {
    type Props: Clone + Eq + 'static;
    type Output: 'static;
    fn render(scope: &mut Scope<'_>, props: Self::Props) -> Result<Self::Output>;
}

/// Component evaluation builds declarations and records reactive reads.
/// Components have stable scoped keys; no host operation is executed here.
pub struct Scope<'a> {
    pub(super) path: Key,
    graph: &'a mut Graph,
    queue: &'a Queue,
    states: &'a mut StateStore,
    seen_states: &'a mut BTreeSet<Key>,
    components: &'a mut ComponentStore,
    seen_components: &'a mut BTreeSet<Key>,
}
impl Scope<'_> {
    /// Compatibility spelling. State::get records the same dependency.
    pub fn read<T: Clone + Eq + 'static>(&mut self, state: &State<T>) -> T {
        state.get()
    }
    pub fn state<T: Clone + Eq + 'static>(
        &mut self,
        name: &str,
        initial: impl FnOnce() -> T,
    ) -> Result<State<T>> {
        let key = self.path.child(name)?;
        if !self.seen_states.insert(key.clone()) {
            return Err(Error::new(format!("duplicate state {key}")));
        }
        let state = self
            .states
            .entry(key.clone())
            .or_insert_with(|| Rc::new(State::new(initial())));
        state
            .downcast_ref::<State<T>>()
            .cloned()
            .ok_or_else(|| Error::new(format!("state type changed: {key}")))
    }
    fn occupy(&mut self, name: &str) -> Result<Key> {
        let key = self.path.child(name)?;
        if !self.graph.occupied.insert(key.clone()) {
            return Err(Error::new(format!("duplicate key {key}")));
        }
        Ok(key)
    }
    pub fn component<C: Component>(&mut self, name: &str, props: C::Props) -> Result<C::Output>
    where
        C::Output: Clone + Eq,
    {
        let output = self.compose::<C>(
            name,
            props,
            Some(|a, b| a.downcast_ref::<C::Output>() == b.downcast_ref::<C::Output>()),
        )?;
        Ok(output
            .downcast_ref::<C::Output>()
            .expect("typed component")
            .clone())
    }

    /// Compose only the declarations. No value flows back to the parent,
    /// so even an unequal child result cannot invalidate the caller.
    pub fn include<C: Component>(&mut self, name: &str, props: C::Props) -> Result<()> {
        self.compose::<C>(name, props, None).map(drop)
    }

    fn compose<C: Component>(
        &mut self,
        name: &str,
        props: C::Props,
        equal: Option<Equal>,
    ) -> Result<Rc<dyn Any>> {
        let mut path = self.occupy(name)?;
        Rc::make_mut(&mut path.lineage).push(TypeId::of::<C>());
        self.seen_components.insert(path.clone());
        let cached = match self.components.get(&path) {
            Some(cached)
                if cached.equal.is_some() == equal.is_some()
                    && cached.props.downcast_ref::<C::Props>() == Some(&props) =>
            {
                cached.clone()
            }
            _ => {
                let next = evaluate(
                    &path,
                    &self.path,
                    Rc::new(props),
                    &mut Context {
                        queue: self.queue,
                        states: self.states,
                        components: self.components,
                    },
                    |s, p| {
                        Ok(Rc::new(C::render(
                            s,
                            p.downcast_ref::<C::Props>().unwrap().clone(),
                        )?))
                    },
                    equal,
                )?;
                self.components.insert(path, next.clone());
                next
            }
        };
        self.graph.merge(&cached.graph)?;
        self.seen_states.extend(cached.states.iter().cloned());
        self.seen_components.extend(cached.children.iter().cloned());
        Ok(cached.output.clone())
    }
    /// Forward references are allowed; graph validation rejects missing/wrong/cyclic bindings.
    pub fn reference<R: Resource>(&self, name: &str) -> Result<Ref<R>> {
        Ok(Ref {
            key: self.path.child(name)?,
            marker: PhantomData,
        })
    }
    pub fn resource<R: Resource>(
        &mut self,
        name: &str,
        props: R::Props,
        inputs: R::Inputs,
    ) -> Result<Ref<R>> {
        self.resource_ordered::<R>(name, props, inputs, Lifecycle::default())
    }
    pub(super) fn resource_ordered<R: Resource>(
        &mut self,
        name: &str,
        props: R::Props,
        inputs: R::Inputs,
        lifecycle: Lifecycle,
    ) -> Result<Ref<R>> {
        let key = self.occupy(name)?;
        let deps = inputs.dependencies();
        // Validation, admission and fault retention must see the same claim.
        let exclusive = crate::resource::host_call(|| Ok(R::exclusive(&props)))?;
        self.graph
            .add_order(key.clone(), TypeId::of::<R>(), lifecycle)?;
        self.graph.nodes.insert(
            key.clone(),
            Rc::new(Spec::<R> {
                props,
                inputs,
                deps,
                exclusive,
            }),
        );
        Ok(Ref {
            key,
            marker: PhantomData,
        })
    }
    /// Product or component policy: a target must not begin a new physical
    /// operation until a predecessor's desired generation is published.
    /// Unlike Inputs this does not borrow or invalidate a native owner.
    pub fn require_ready<A: Resource, B: Resource>(
        &mut self,
        target: &Ref<A>,
        predecessor: &Ref<B>,
    ) -> Result<()> {
        self.graph.add_order(
            target.key.clone(),
            TypeId::of::<A>(),
            Lifecycle {
                start_after: vec![OrderRef {
                    key: predecessor.key.clone(),
                    kind: TypeId::of::<B>(),
                }],
                retire_after: vec![],
            },
        )
    }

    /// When both owners are removed, a predecessor must have supplied its
    /// retirement proof before the target retires. No implicit deletion of
    /// a retained predecessor, no native handle access.
    pub fn require_retired<A: Resource, B: Resource>(
        &mut self,
        target: &Ref<A>,
        predecessor: &Ref<B>,
    ) -> Result<()> {
        self.graph.add_order(
            target.key.clone(),
            TypeId::of::<A>(),
            Lifecycle {
                start_after: vec![],
                retire_after: vec![OrderRef {
                    key: predecessor.key.clone(),
                    kind: TypeId::of::<B>(),
                }],
            },
        )
    }
}

struct Context<'a> {
    queue: &'a Queue,
    states: &'a mut StateStore,
    components: &'a mut ComponentStore,
}
type Render = fn(&mut Scope<'_>, &dyn Any) -> Result<Rc<dyn Any>>;
type Equal = fn(&dyn Any, &dyn Any) -> bool;
fn evaluate(
    path: &Key,
    parent: &Key,
    props: Rc<dyn Any>,
    cx: &mut Context<'_>,
    render: Render,
    equal: Option<Equal>,
) -> Result<Rc<CachedComponent>> {
    let mut graph = Graph::default();
    let mut states = BTreeSet::new();
    let mut children = BTreeSet::new();
    let (output, observer) = track(path, cx.queue, || {
        render(
            &mut Scope {
                path: path.clone(),
                graph: &mut graph,
                queue: cx.queue,
                states: cx.states,
                seen_states: &mut states,
                components: cx.components,
                seen_components: &mut children,
            },
            props.as_ref(),
        )
    })?;
    graph.normalize();
    Ok(Rc::new(CachedComponent {
        props,
        output,
        graph,
        parent: parent.clone(),
        _observer: observer,
        evaluate: render,
        equal,
        states,
        children,
    }))
}

/// Event-loop integration: set/dispatch renders and commits, flush polls pending retirement.
/// A clean flush with no queued readers does not evaluate components.
pub struct App<F, O> {
    pub(super) id: u64,
    render: F,
    pub(super) runtime: Runtime,
    desired: Option<Graph>,
    plan: Plan,
    output: Option<O>,
    queue: Queue,
    root: Option<Rc<Observer>>,
    states: StateStore,
    components: ComponentStore,
    pending: bool,
    pub(super) closed: bool,
    renders: u64,
    validations: u64,
    commits: u64,
}
impl<O, F: Fn(&mut Scope<'_>) -> Result<O>> App<F, O> {
    pub fn new(render: F) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(1);
        let mut current = NEXT.load(Ordering::Relaxed);
        let id = loop {
            let next = current
                .checked_add(1)
                .expect("application identity overflow");
            match NEXT.compare_exchange_weak(current, next, Ordering::Relaxed, Ordering::Relaxed) {
                Ok(id) => break id,
                Err(observed) => current = observed,
            }
        };
        Self {
            id,
            render,
            runtime: Runtime::new(),
            desired: None,
            plan: Plan::default(),
            output: None,
            queue: Rc::default(),
            root: None,
            states: BTreeMap::new(),
            components: BTreeMap::new(),
            pending: false,
            closed: false,
            renders: 0,
            validations: 0,
            commits: 0,
        }
    }
    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }
    pub fn output(&self) -> Option<&O> {
        self.output.as_ref()
    }
    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> {
        self.runtime.get(reference)
    }
    pub fn run_task<R: Task>(&mut self, reference: &Ref<R>) -> Result<R::Output> {
        if self.closed || self.desired.is_none() || !self.queue.borrow().is_empty() {
            return Err(Error::new("task requires a committed desired state"));
        }
        self.runtime.run_task(reference)
    }
    pub fn render_count(&self) -> u64 {
        self.renders
    }
    pub fn validation_count(&self) -> u64 {
        self.validations
    }
    pub fn commit_count(&self) -> u64 {
        self.commits
    }
    pub fn set<T: Clone + Eq + 'static>(&mut self, state: &State<T>, value: T) -> Result<Status> {
        state.set(value);
        self.settle(64)
    }
    pub fn dispatch(&mut self, event: impl FnOnce()) -> Result<Status> {
        event();
        self.settle(64)
    }
    pub(super) fn dirty(&self) -> bool {
        self.desired.is_none() || !self.queue.borrow().is_empty()
    }
    pub fn flush(&mut self) -> Result<Status> {
        let status = self.flush_step()?;
        self.runtime.fault().cloned().map_or(Ok(status), Err)
    }
    pub(super) fn flush_step(&mut self) -> Result<Status> {
        self.runtime.events.clear();
        if self.closed {
            return Err(Error::new("app closed"));
        }
        let mut changed = false;
        let mut delta = None;
        if self.dirty() {
            let mut batch = Batch::begin(&self.queue);
            delta = self.render_changes(&batch.keys)?;
            batch.keys.clear();
            changed = delta
                .as_ref()
                .is_none_or(|d| d.topology || !d.keys.is_empty());
        }
        if !changed && !self.pending {
            self.runtime.events.clear();
            return Ok(Status::Stable);
        }
        // A pending physical transition can require work even when all
        // declarations are equal. Only settled snapshots support a delta.
        if self.pending {
            delta = None;
        }
        self.pending = true;
        self.commits += 1;
        let status = self.runtime.reconcile(
            self.desired.as_ref().expect("rendered graph"),
            &self.plan,
            changed,
            delta.as_ref(),
        )?;
        self.pending = matches!(status, Status::Pending(_)) || self.runtime.fault().is_some();
        Ok(status)
    }
    /// Observe mounted hosts at an external control-plane event boundary.
    /// This never creates a hidden background thread.
    pub fn poll(&mut self) -> Result<Status> {
        if self.closed {
            return Err(Error::new("app closed"));
        }
        if self.runtime.observe()? {
            self.pending = true;
        }
        self.settle(64)
    }
    /// A queued observation can never act on a replacement generation or
    /// on a newer committed revision. The host must observe actual state;
    /// this notification is not a native completion certificate.
    pub fn observe_at(&mut self, stamp: &Stamp) -> Result<Option<Status>> {
        if self.closed || !self.queue.borrow().is_empty() {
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
        let status = self.settle_step(max_rounds)?;
        self.runtime.fault().cloned().map_or(Ok(status), Err)
    }

    pub fn shutdown(&mut self) -> Result<Status> {
        self.closed = true;
        self.runtime.shutdown()
    }
}

#[cfg(test)]
mod differential;
mod render;
