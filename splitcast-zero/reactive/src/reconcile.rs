//! Retained mounted graph; reconciliation, compensation, and task execution.
use crate::{Error, Result, Access, Key, Ref, Resource, Health, Readiness, Retirement, Task};
use crate::graph::{Diff, Graph, retirement_edges, topo};
use crate::resource::{Edge, MountedGraph, host_call, typed};
use std::{any::TypeId, collections::{BTreeMap, BTreeSet}};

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
    pub(super) events: Vec<Event>,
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
        let result = host_call(|| old.host.retire(old.props.as_ref(), old.inputs.as_ref(), &Access { mounted: &self.mounted, allowed: &old.deps, mounting: false }));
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
    pub(super) fn reconcile(&mut self, graph: &Graph, desired_order: &[Key]) -> Result<Status> {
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
                let ready = host_call(|| node.host.ready(node.props.as_ref(), node.inputs.as_ref(), &Access { mounted: &self.mounted, allowed: &node.deps, mounting: false }));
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
    pub(super) fn observe(&mut self) -> Result<bool> {
        if let Some(e) = &self.fault { return Err(e.clone()); }
        if !self.settled { return Ok(false); }
        let mut invalid = self.stale.clone();
        for key in self.order() {
            let node = &self.mounted[&key];
            if node.deps.iter().any(|d| invalid.contains(&d.key)) {
                invalid.insert(key);
                continue;
            }
            let result = host_call(|| node.host.observe(node.props.as_ref(), node.inputs.as_ref(), &Access { mounted: &self.mounted, allowed: &node.deps, mounting: false }));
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
    pub(super) fn run_task<R: Task>(&mut self, reference: &Ref<R>) -> Result<R::Output> {
        if !self.settled || self.fault.is_some() {
            return Err(Error::new("task requires a stable runtime"));
        }
        let key = &reference.key;
        let node = self.mounted.get(key).ok_or_else(|| Error::new("task absent"))?;
        if node.kind != TypeId::of::<R>() || !node.ready || node.retiring || node.invoked {
            return Err(Error::new("task unavailable or already invoked"));
        }
        let mut node = self.mounted.remove(key).expect("validated task");
        node.invoked = true;
        let result = host_call(|| {
            let task = node.host.any_mut().downcast_mut::<R>()
                .ok_or_else(|| Error::new("wrong task type"))?;
            task.run(typed(node.props.as_ref())?, typed(node.inputs.as_ref())?,
                &Access { mounted: &self.mounted, allowed: &node.deps, mounting: false })
        });
        self.mounted.insert(key.clone(), node);
        // A failed task is terminal for its generation. Keep the native
        // ownership graph available for ordinary compensation/shutdown.
        match result { Ok(output) => Ok(output), Err(error) => self.fail("task", key, error) }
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
