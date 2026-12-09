//! Retained mounted graph; reconciliation, compensation, and task execution.
use crate::{Error, Result, Access, Key, Ref, Resource, Health, Readiness, Retirement, Task};
use crate::graph::{Graph, retirement_edges, topo};
use crate::model::{Intent, Phase, Effect, Evidence};
use crate::resource::{Edge, MountedGraph, host_call, typed};
use std::{any::TypeId, collections::{BTreeMap, BTreeSet}};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status { Stable, Pending(Key) }
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event { Mount(Key), Update(Key), Retire(Key), Pending(Key), Ready(Key) }

/// A committed generation and revision, distinct from a logical Ref.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp { key: Key, generation: u64, revision: u64 }
impl Stamp {
    pub fn generation(&self) -> u64 { self.generation }
    pub fn revision(&self) -> u64 { self.revision }
}

/// Owns live resources, not merely the last desired graph.
/// Explicit shutdown is required. An uncertified handle is quarantined on Drop.
#[must_use]
#[derive(Default)]
pub struct Runtime {
    mounted: MountedGraph,
    mounted_order: Vec<Key>,
    fault: Option<Error>,
    settled: bool,
    readiness_only: bool,
    pub(super) events: Vec<Event>,
    stale: BTreeSet<Key>,
    next_generation: u64,
    quarantine: BTreeSet<Key>,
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
        old.phase.begin_retire();
        let result = host_call(|| old.host.retire(old.props.as_ref(), old.inputs.as_ref(), &Access { mounted: &self.mounted, allowed: &old.deps, mounting: false }));
        match result {
            Ok(Retirement::Ready) => {
                old.phase.retired(Evidence::Complete);
                self.stale.remove(key);
                self.mounted_order.retain(|k| k != key);
                // Move the dependency list out before Drop. A destructor
                // panic must not lose the closure on subsequent shutdowns.
                let dependencies = std::mem::take(&mut old.deps);
                if let Err(e) = host_call(|| { drop(old); Ok(()) }) {
                    self.quarantine.extend(dependencies.into_iter().map(|d| d.key));
                    return self.fail("drop", key, e);
                }
                self.events.push(Event::Retire(key.clone()));
                Ok(Status::Stable)
            }
            Ok(Retirement::Pending) => {
                old.phase.retired(Evidence::Pending);
                self.mounted.insert(key.clone(), old);
                self.events.push(Event::Pending(key.clone()));
                Ok(Status::Pending(key.clone()))
            }
            Err(e) => {
                old.phase.retired(Evidence::Unknown);
                self.mounted.insert(key.clone(), old);
                self.fail("retire", key, e)
            }
        }
    }
    pub(super) fn reconcile(&mut self, graph: &Graph, desired_order: &[Key], desired_changed: bool) -> Result<Status> {
        if let Some(e) = &self.fault { return Err(e.clone()); }
        self.events.clear();
        let resume = self.readiness_only && !desired_changed && self.stale.is_empty();
        self.readiness_only = false;
        let mut changes = BTreeMap::new();
        self.settled = false;
        if !resume {
            let old_order = &self.mounted_order;
            for key in old_order {
                let old = &self.mounted[key];
                let change = if self.stale.contains(key) { Intent::Replace } else {
                    match graph.nodes.get(key) {
                        Some(new) => host_call(|| Ok(new.diff(old)))?,
                        None => Intent::Absent,
                    }
                };
                if change != Intent::Keep { changes.insert(key.clone(), change); }
            }
            // Solve monotone invalidation closure. A new consumer of an already
            // reserved payload needs a fresh producer generation. Merely removing
            // a consumer does not retire its producer (draining may need it).
            // Each old node can be upgraded to Replace at most once.
            loop {
                let mut changed = false;
                for key in old_order {
                    if changes.get(key).is_some_and(|i| i.removes()) { continue; }
                    if self.mounted[key].deps.iter().any(|d| {
                        match changes.get(&d.key) {
                            None | Some(Intent::Keep) => false,
                            Some(Intent::Update) => d.edge == Edge::Strict,
                            _ => true,
                        }
                    }) {
                        changes.insert(key.clone(), Intent::Replace);
                    }
                }
                for (key, spec) in &graph.nodes {
                    if self.mounted.contains_key(key) && !changes.get(key).is_some_and(|i| i.removes()) { continue; }
                    for d in spec.deps() {
                        if d.edge == Edge::Consume
                            && self.mounted.get(&d.key).is_some_and(|n| n.claimed)
                            && !changes.get(&d.key).is_some_and(|intent| intent.removes()) {
                            changes.insert(d.key.clone(), Intent::Replace);
                            changed = true;
                        }
                    }
                }
                if !changed { break; }
            }
            // No new mount occurs during removal: mixing two independently
            // validated retirement orders can introduce a cycle. Within the
            // removal wave only the blocked dependency closure must wait.
            if changes.values().any(|change| change.removes()) {
                if let Status::Pending(k) = self.drain(|key| changes.get(key).is_some_and(|i| i.removes()))? {
                    return Ok(Status::Pending(k));
                }
            }
            // Ordering policy is not physical identity. Once the old removal
            // phase is complete, retained nodes form an induced subgraph of the
            // validated desired graph. Adopt new ordering without recreating them.
            for (key, node) in &mut self.mounted {
                let after = graph.retire_after(key);
                if node.retire_after.as_slice() != after { node.retire_after = after.to_vec(); }
            }
        }
        let mut pending = None;
        let mut unavailable = BTreeSet::new();
        for key in desired_order.iter().cloned() {
            let phase = self.mounted.get(&key).map_or(Phase::Vacant, |n| n.phase);
            let intent = changes.get(&key).copied().unwrap_or(Intent::Keep);
            if phase.select(intent, true, true) == Effect::Idle { continue; }
            let spec = &graph.nodes[&key];
            // The topological order establishes readiness in the common
            // case. After a pending predecessor, inspect the actual
            // readiness conditions, not just whether a handle exists.
            let ready = pending.is_none() || (
                spec.deps().iter().all(|d| !unavailable.contains(&d.key) && self.mounted.get(&d.key).is_some_and(|n| n.phase.published()))
                && graph.start_after(&key).iter().all(|d| !unavailable.contains(&d.key) && self.mounted.get(&d.key).is_some_and(|n| n.phase.published()))
            );
            let effect = phase.select(if phase == Phase::Vacant { Intent::Keep } else { intent }, ready, true);
            match effect {
                Effect::Blocked => {
                    // Missing and preparing nodes are already unavailable.
                    // Only a published generation awaiting an update needs
                    // an additional revision barrier.
                    if phase.published() { unavailable.insert(key); }
                    continue;
                },
                Effect::Idle | Effect::AwaitReady => {},
                Effect::Update => {
                    let mut old = self.mounted.remove(&key).expect("mounted node");
                    let revision = old.revision.checked_add(1);
                    let result = match revision {
                        Some(revision) => host_call(|| spec.update(&mut old, &self.mounted)).map(|()| old.revision = revision),
                        None => Err(Error::new("generation revision exhausted")),
                    };
                    self.mounted.insert(key.clone(), old);
                    if let Err(e) = result { return self.fail("update", &key, e); }
                    self.events.push(Event::Update(key.clone()));
                }
                Effect::Acquire => {
                    let Some(generation) = self.next_generation.checked_add(1) else {
                        return self.fail("mount", &key, Error::new("generation identity exhausted"));
                    };
                    for d in spec.deps().iter().filter(|d| d.edge == Edge::Consume) {
                        let producer = self.mounted.get_mut(&d.key).expect("validated dependency mounted");
                        if producer.claimed { return self.fail("mount", &key, Error::new("affine generation already reserved")); }
                        producer.claimed = true;
                    }
                    self.next_generation = generation;
                    match host_call(|| spec.mount(&self.mounted, graph.retire_after(&key))) {
                        Ok(mut new) => {
                            new.generation = generation;
                            self.mounted.insert(key.clone(), new);
                            self.mounted_order.push(key.clone());
                            self.events.push(Event::Mount(key.clone()));
                        }
                        Err(e) => return self.fail("mount", &key, e),
                    }
                }
                Effect::Retire => return self.fail("commit", &key, Error::new("unretired generation in publication wave")),
            }
            if self.mounted[&key].phase.select(Intent::Keep, ready, true) == Effect::AwaitReady {
                let mut node = self.mounted.remove(&key).expect("mounted node");
                let result = host_call(|| node.host.ready(node.props.as_ref(), node.inputs.as_ref(), &Access { mounted: &self.mounted, allowed: &node.deps, mounting: false }));
                node.phase.ready(match &result {
                    Ok(Readiness::Ready) => Evidence::Complete,
                    Ok(Readiness::Pending) => Evidence::Pending,
                    Err(_) => Evidence::Unknown,
                });
                self.mounted.insert(key.clone(), node);
                match result {
                    Ok(Readiness::Ready) => self.events.push(Event::Ready(key)),
                    Ok(Readiness::Pending) => {
                        self.events.push(Event::Pending(key.clone()));
                        pending.get_or_insert(key);
                    }
                    Err(e) => return self.fail("readiness", &key, e),
                }
            }
        }
        if let Some(k) = pending {
            // No removal or update remains if every blocked operation is
            // acquisition/publication. On an unchanged declaration the next
            // poll can resume that wave without recomputing invalidation.
            self.readiness_only = unavailable.is_empty() && self.stale.is_empty();
            return Ok(Status::Pending(k));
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
    fn drain(&mut self, remove: impl Fn(&Key) -> bool) -> Result<Status> {
        // Capture a valid order before effects. Preserve blockers on partial
        // shutdown, including failures. Compute the reverse closure lazily
        // on the exceptional path instead of building an additional graph
        // for every successful commit.
        let order = self.retirement_order()?;
        let mut blocked = self.quarantine.clone();
        let mut pending = None;
        let mut error = None;
        for key in &order {
            if !remove(key) { continue; }
            let phase = self.mounted[key].phase;
            let failed = if phase.select(Intent::Absent, true, !blocked.contains(key)) == Effect::Blocked {
                true
            } else {
                // retire() preserves dependency targets if Drop panics.
                match self.retire(key) {
                    Ok(Status::Stable) => false,
                    Ok(Status::Pending(k)) => { pending.get_or_insert(k); true },
                    Err(e) => { error.get_or_insert(e); true },
                }
            };
            if failed {
                if let Some(node) = self.mounted.get(key) {
                    blocked.extend(node.deps.iter().map(|d| d.key.clone()));
                } else {
                    // The owner is gone, but the dependency proof is not.
                    // Retain explicit retirement successors too.
                    self.quarantine.extend(self.mounted.iter().filter(|(_,n)|
                        n.retire_after.iter().any(|d| &d.key == key)).map(|(k,_)| k.clone()));
                    blocked.extend(self.quarantine.iter().cloned());
                }
                blocked.extend(self.mounted.iter().filter(|(_,n)|
                    n.retire_after.iter().any(|d| &d.key == key)).map(|(k,_)| k.clone()));
            }
        }
        if let Some(e) = error { return Err(e); }
        if !self.quarantine.is_empty() {
            return Err(Error::new("dependency closure quarantined after destructor failure"));
        }
        if let Some(k) = pending { return Ok(Status::Pending(k)); }
        Ok(Status::Stable)
    }

    /// Explicit compensation, including after a host fault.
    pub fn shutdown(&mut self) -> Result<Status> {
        self.settled = false;
        self.events.clear();
        let result = self.drain(|_| true)?;
        if result == Status::Stable {
            self.fault = None;
            self.stale.clear();
        }
        Ok(result)
    }

    pub(super) fn run_task<R: Task>(&mut self, reference: &Ref<R>) -> Result<R::Output> {
        if !self.settled || self.fault.is_some() {
            return Err(Error::new("task requires a stable runtime"));
        }
        let key = &reference.key;
        let node = self.mounted.get(key).ok_or_else(|| Error::new("task absent"))?;
        if node.kind != TypeId::of::<R>() || !node.phase.published() || node.invoked {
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
    pub fn stamp<R: Resource>(&self, reference: &Ref<R>) -> Result<Stamp> {
        self.get(reference)?;
        let node = &self.mounted[&reference.key];
        Ok(Stamp { key: reference.key.clone(), generation: node.generation, revision: node.revision })
    }
    pub fn is_current(&self, stamp: &Stamp) -> bool {
        self.settled && self.mounted.get(&stamp.key).is_some_and(|n|
            n.phase.published() && n.generation == stamp.generation && n.revision == stamp.revision)
    }
    pub(super) fn observe_at(&mut self, stamp: &Stamp) -> Result<Option<bool>> {
        if !self.is_current(stamp) { return Ok(None); }
        let node = &self.mounted[&stamp.key];
        let result = host_call(|| node.host.observe(node.props.as_ref(), node.inputs.as_ref(),
            &Access { mounted: &self.mounted, allowed: &node.deps, mounting: false }));
        match result {
            Ok(Health::Current) => Ok(Some(false)),
            Ok(Health::Replace) => { self.stale.insert(stamp.key.clone()); Ok(Some(true)) },
            Err(e) => self.fail("observe", &stamp.key, e),
        }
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
