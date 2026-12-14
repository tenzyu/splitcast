//! One registry of physical generations. Logical publication is an index,
//! not ownership. The native bindings are fixed at acquisition.
use crate::graph::{Delta, Graph, OrderRef, Plan, topo};
use crate::model::{Evidence, Intent, Phase};
use crate::resource::{
    Binding, Callback, Edge, Mounted, PendingOperation, Registry, host_call, typed,
};
use crate::{
    Access, Completion, Error, ExclusiveKey, Handover, Health, Key, Operation, OperationKind,
    Readiness, Ref, Resource, Result, Retirement, Task,
};
use std::{
    any::TypeId,
    collections::{BTreeMap, BTreeSet},
};

enum Drain<'a> {
    Withdraw(&'a Graph),
    Shutdown,
    Continue,
}

#[derive(Clone, Copy)]
enum Admission {
    Fresh,
    Mixed,
    Candidate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Status {
    Stable,
    Pending(Key),
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    Mount(Key),
    Update(Key),
    Retire(Key),
    Pending(Key),
    Ready(Key),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stamp {
    key: Key,
    generation: u64,
    revision: u64,
}
impl Stamp {
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

#[derive(Debug)]
struct Fault {
    key: Key,
    error: Error,
    // A failed acquisition/current owner prevents a fresh attempt at that
    // intent. A retired, disjoint generation cannot veto a later owner.
    blocks_intent: bool,
    unknown_owner: bool,
    protected: Vec<u64>,
    exclusive: Option<ExclusiveKey>,
}
#[must_use]
#[derive(Default)]
/// Published owners cannot be overwritten without retirement evidence.
/// ```compile_fail,E0599
/// use splitcast_zero_reactive::{Ref, Resource, Result, Runtime};
/// fn replace<R: Resource>(rt: &mut Runtime, key: &Ref<R>, value: R) -> Result<()> {
///     *rt.get_mut(key)? = value;
///     Ok(())
/// }
/// ```
pub struct Runtime {
    registry: Registry,
    // One physical fault ledger, including non-callable acquisition/drop
    // tombstones. No separate logical fault, claim or quarantine registry.
    faults: BTreeMap<u64, Fault>,
    stale: BTreeSet<Key>,
    next_generation: u64,
    next_operation: u64,
    readiness_only: bool,
    pub(super) events: Vec<Event>,
}

impl Runtime {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    pub fn mounted_len(&self) -> usize {
        self.registry.owners.len()
    }
    pub fn retirement_certified(&self) -> bool {
        self.registry.owners.is_empty() && !self.faults.values().any(|f| f.unknown_owner)
    }
    pub fn fault(&self) -> Option<&Error> {
        self.faults.values().next().map(|f| &f.error)
    }
    pub fn fault_at<R: Resource>(&self, reference: &Ref<R>) -> Option<&Error> {
        self.faults
            .values()
            .find(|f| f.key == reference.key && f.blocks_intent)
            .map(|f| &f.error)
    }
    pub(super) fn outcome(&self, status: Status) -> crate::Outcome {
        use crate::Progress;
        let progress = match status {
            Status::Stable => Progress::Idle,
            Status::Pending(key) => {
                // Pollable work takes precedence over an external ticket. An
                // unavailable owner alone is not a reason to wake repeatedly.
                let mut progress = if self.faults.is_empty() {
                    Progress::Poll(key)
                } else {
                    Progress::Blocked(key)
                };
                for owner in self.registry.owners.values() {
                    if let Some(op) = owner.operation {
                        if !op.external {
                            progress = Progress::Poll(owner.key.clone());
                            break;
                        }
                        progress = Progress::Awaiting(owner.key.clone());
                    }
                }
                progress
            }
        };
        crate::Outcome {
            progress,
            faults: self.faults.values().map(|f| f.error.clone()).collect(),
        }
    }
    /// Faults of a superseded owner remain inspectable without blocking
    /// acquisition through a different, independently published generation.
    pub fn fault_generation(&self, stamp: &Stamp) -> Option<&Error> {
        self.faults
            .get(&stamp.generation)
            .filter(|f| f.key == stamp.key)
            .map(|f| &f.error)
    }
    fn blocked_intent(&self, key: &Key) -> bool {
        self.faults
            .values()
            .any(|f| f.key == *key && f.blocks_intent)
    }
    fn protected(&self, generation: u64) -> bool {
        self.faults
            .values()
            .any(|f| f.protected.contains(&generation))
    }
    fn unknown_at(&self, key: &Key) -> bool {
        self.faults
            .values()
            .any(|f| f.unknown_owner && f.key == *key)
    }
    fn failure_blocks(&self, key: &Key, generation: u64) -> bool {
        if self.registry.candidates.get(key) == Some(&generation) {
            return true;
        }
        if self
            .registry
            .primary
            .get(key)
            .is_some_and(|id| *id != generation)
        {
            return false;
        }
        // If already preparing an independently owned successor, a fault
        // of the old primary cannot veto that candidate's publication.
        !self
            .registry
            .candidates
            .get(key)
            .and_then(|id| self.registry.owners.get(id))
            .is_some_and(|n| n.policy == Handover::Parallel)
    }
    fn record_fault(
        &mut self,
        operation: &str,
        key: &Key,
        generation: u64,
        error: Error,
        blocks_intent: bool,
    ) -> &mut Fault {
        self.faults.entry(generation).or_insert_with(|| Fault {
            key: key.clone(),
            error: Error::new(format!(
                "{operation} {key} generation {generation}: {error}"
            )),
            blocks_intent,
            unknown_owner: false,
            protected: vec![],
            exclusive: None,
        })
    }
    fn fail(&mut self, operation: &str, key: &Key, generation: u64, error: Error) {
        let blocks = self.failure_blocks(key, generation);
        self.record_fault(operation, key, generation, error, blocks);
    }

    /// The admission mask is the forward closure of planned removals and
    /// unresolved physical-use obligations. It is not a release certificate
    /// and does not mark healthy protected producers as failed.
    fn mask_faults(&mut self) {
        for f in self.faults.values() {
            self.registry.hidden.extend(f.protected.iter().copied());
        }
        if !self.registry.hidden.is_empty() {
            for (id, n) in &self.registry.owners {
                if n.deps
                    .iter()
                    .any(|b| self.registry.hidden.contains(&b.generation))
                {
                    self.registry.hidden.insert(*id);
                }
            }
        }
    }
    fn fail_preparation(&mut self, node: &Mounted, error: Error) {
        let key = &node.key;
        let id = node.generation;
        self.fail("readiness", key, id, error);
        if self.registry.candidates.get(key) == Some(&id) && node.policy != Handover::Parallel {
            if let Some(old) = self.registry.primary.get(key).copied() {
                self.faults.get_mut(&id).unwrap().protected.push(old);
                self.registry.owners.get_mut(&old).unwrap().phase.revoke();
            }
        }
        self.mask_faults();
    }
    fn fail_retirement(&mut self, node: &Mounted, error: Error) {
        let key = &node.key;
        self.fail("retire", key, node.generation, error);
        if let Some(candidate) = self.registry.candidates.get(key).copied() {
            if candidate != node.generation
                && self.registry.owners[&candidate].policy != Handover::Parallel
            {
                self.registry
                    .owners
                    .get_mut(&candidate)
                    .unwrap()
                    .phase
                    .revoke();
            }
        }
    }

    fn ticket(&mut self, node: &Mounted, kind: OperationKind) -> Result<Operation> {
        if let Some(p) = node.operation {
            if p.ticket.kind == kind {
                return Ok(p.ticket);
            }
        }
        self.next_operation = self
            .next_operation
            .checked_add(1)
            .ok_or_else(|| Error::new("operation identity exhausted"))?;
        Ok(Operation {
            app: node.key.app,
            generation: node.generation,
            serial: self.next_operation,
            kind,
        })
    }

    /// Revoke only actual users of invalid physical generations. Old owners
    /// still hold their dependencies until certified retirement.
    fn revoke_invalid(&mut self) {
        // Every binding points to an older acquisition, so ascending owner
        // order computes the transitive closure in one pass.
        for id in self.registry.owners.keys().copied().collect::<Vec<_>>() {
            let invalid = self.registry.owners[&id].deps.iter().any(|b| {
                !self
                    .registry
                    .owners
                    .get(&b.generation)
                    .is_some_and(|n| n.phase.published())
            });
            if invalid {
                self.registry.owners.get_mut(&id).unwrap().phase.revoke();
            }
        }
    }

    fn ready_for(&self, graph: &Graph, key: &Key, blocked: &BTreeSet<Key>) -> bool {
        graph.nodes[key]
            .deps()
            .iter()
            .all(|d| !blocked.contains(&d.key) && self.available(&d.key).is_some())
            && graph
                .start_after(key)
                .iter()
                .all(|d| !blocked.contains(&d.key) && self.available(&d.key).is_some())
    }

    // Only actual physical owners participate in retirement. An order-only
    // predicate is checked when both owners retire; it grants no borrow.
    fn retirement_graph(
        &self,
        extra: Option<(u64, &Key, &[Binding], &[OrderRef])>,
    ) -> BTreeMap<u64, Vec<u64>> {
        // A temporal predicate applies to every physical generation of its
        // logical predecessor, including a prospective handover candidate.
        let mut by_key = BTreeSet::new();
        let mut edges = BTreeMap::new();
        for (&id, node) in &self.registry.owners {
            edges.insert(id, vec![]);
            by_key.insert((&node.key, id));
        }
        if let Some((id, key, _, _)) = extra {
            edges.insert(id, vec![]);
            by_key.insert((key, id));
        }
        let mut add = |id: u64, deps: &[Binding], after: &[OrderRef]| {
            for b in deps {
                if let Some(predecessors) = edges.get_mut(&b.generation) {
                    predecessors.push(id);
                }
            }
            let predecessors = edges.get_mut(&id).expect("registered owner");
            for order in after {
                let matching = by_key.range((&order.key, 0)..=(&order.key, u64::MAX));
                predecessors.extend(matching.map(|&(_, generation)| generation));
            }
        };
        for (id, n) in &self.registry.owners {
            add(*id, &n.deps, &n.retire_after);
        }
        if let Some((id, _, deps, after)) = extra {
            add(id, deps, after);
        }
        edges
    }

    fn acquire(
        &mut self,
        graph: &Graph,
        key: &Key,
        policy: Handover,
        admission: Admission,
    ) -> Result<Option<u64>> {
        let spec = &graph.nodes[key];
        let exclusive = spec.exclusive();
        if exclusive.is_some_and(|claim| {
            self.faults
                .values()
                .any(|f| f.unknown_owner && f.exclusive == Some(claim))
                || self
                    .registry
                    .owners
                    .values()
                    .any(|n| n.spec.exclusive() == Some(claim))
        }) {
            return Ok(None);
        }
        let bindings = self.registry.bind(spec.deps())?;
        let id = self
            .next_generation
            .checked_add(1)
            .ok_or_else(|| Error::new("generation identity exhausted"))?;
        // The union of two valid desired orders need not be valid. Reject
        // a prospective mixed-generation retirement cycle BEFORE effects.
        if !matches!(admission, Admission::Fresh)
            && (!graph.retire_after(key).is_empty()
                || self
                    .registry
                    .owners
                    .values()
                    .any(|n| !n.retire_after.is_empty()))
        {
            if topo(self.retirement_graph(Some((id, key, &bindings, graph.retire_after(key)))))
                .is_err()
            {
                return Ok(None);
            }
        }
        for b in bindings
            .iter()
            .filter(|b| b.dependency.edge == Edge::Consume)
        {
            if self.registry.owners[&b.generation].claimed {
                return Ok(None);
            }
        }
        for b in bindings
            .iter()
            .filter(|b| b.dependency.edge == Edge::Consume)
        {
            self.registry.owners.get_mut(&b.generation).unwrap().claimed = true;
        }
        self.next_generation = id;
        match host_call(|| {
            spec.clone().mount(
                key.clone(),
                &self.registry,
                &bindings,
                graph.retire_after(key),
            )
        }) {
            Ok(mut node) => {
                node.generation = id;
                node.deps = bindings;
                node.policy = policy;
                self.registry
                    .link(node, matches!(admission, Admission::Candidate));
                self.events.push(Event::Mount(key.clone()));
                Ok(Some(id))
            }
            Err(error) => {
                let unknown = !error.clean_rejection();
                let predecessor = if unknown && policy != Handover::Parallel {
                    self.registry.primary.get(key).copied()
                } else {
                    None
                };
                if let Some(old) = predecessor {
                    self.registry.owners.get_mut(&old).unwrap().phase.revoke();
                }
                let fault = self.record_fault("mount", key, id, error, true);
                if unknown {
                    fault.unknown_owner = true;
                    fault.exclusive = exclusive;
                    fault
                        .protected
                        .extend(bindings.iter().map(|b| b.generation));
                    fault.protected.extend(predecessor);
                }
                self.mask_faults();
                Ok(None)
            }
        }
    }

    fn prepare(&mut self, id: u64) -> Result<()> {
        if self.registry.owners[&id].phase != Phase::Preparing {
            return Ok(());
        }
        if self.registry.owners[&id]
            .operation
            .is_some_and(|p| p.external)
        {
            return Ok(());
        }
        let mut node = self.registry.owners.remove(&id).expect("preparing owner");
        let key = node.key.clone();
        let ticket = match self.ticket(&node, OperationKind::Readiness) {
            Ok(ticket) => ticket,
            Err(e) => {
                self.registry.owners.insert(id, node);
                return Err(e);
            }
        };
        let result = {
            let access = Access {
                registry: &self.registry,
                allowed: &node.deps,
                callback: Callback::Operation(ticket),
            };
            host_call(|| {
                node.host
                    .ready(node.spec.props(), node.spec.inputs(), &access)
            })
        };
        match result {
            Ok(Readiness::Ready) => {
                node.phase.ready(Evidence::Complete);
                node.operation = None;
            }
            Ok(Readiness::Pending | Readiness::Awaiting) => {
                node.operation = Some(PendingOperation {
                    ticket,
                    external: result == Ok(Readiness::Awaiting),
                });
                self.events.push(Event::Pending(key.clone()));
            }
            Err(error) => {
                node.operation = None;
                node.phase.ready(Evidence::Unknown);
                self.fail_preparation(&node, error);
            }
        }
        self.registry.owners.insert(id, node);
        Ok(())
    }

    fn publish(&mut self, id: u64) -> bool {
        let n = &self.registry.owners[&id];
        if n.phase != Phase::Prepared
            || self.blocked_intent(&n.key)
            || self.registry.hidden.contains(&id)
            || n.deps.iter().any(|b| !self.registry.usable(b.generation))
        {
            return false;
        }
        let key = n.key.clone();
        let predecessor = self
            .registry
            .primary
            .get(&key)
            .is_some_and(|old| *old != id);
        if !n.policy.can_publish(predecessor) {
            return false;
        }
        let replaced = self
            .registry
            .primary
            .get(&key)
            .copied()
            .filter(|old| *old != id);
        if let Some(old) = replaced {
            self.registry.owners.get_mut(&old).unwrap().phase.revoke();
        }
        let node = self.registry.owners.get_mut(&id).unwrap();
        assert!(node.phase.publish(node.policy, predecessor));
        self.registry.candidates.remove(&key);
        self.registry.primary.insert(key.clone(), id);
        self.events.push(Event::Ready(key));
        if replaced.is_some() {
            self.revoke_invalid();
        }
        true
    }

    fn forget_owner(&mut self, mut node: Mounted) {
        let key = node.key.clone();
        let generation = node.generation;
        let blocks = self.failure_blocks(&key, generation);
        self.registry.unlink(&node);
        self.registry.hidden.remove(&generation);
        let deps = std::mem::take(&mut node.deps);
        let exclusive = node.spec.exclusive();
        if let Err(error) = host_call(|| {
            drop(node);
            Ok(())
        }) {
            let fault = self.record_fault("drop", &key, generation, error, blocks);
            fault.unknown_owner = true;
            fault.exclusive = exclusive;
            fault
                .protected
                .extend(deps.into_iter().map(|b| b.generation));
            self.mask_faults();
        } else {
            if let Some(fault) = self.faults.get_mut(&generation) {
                // Native retirement proved that this owner has no further
                // readers; its temporary overlap obligation can be discharged.
                fault.protected.clear();
            }
            self.events.push(Event::Retire(key));
        }
    }

    fn retire(&mut self, id: u64) -> Result<()> {
        let mut node = self.registry.owners.remove(&id).expect("retiring owner");
        // The completion of an externally issued readiness operation must
        // arrive before invoking retirement. Cancellation is not completion.
        if node.operation.is_some_and(|p| p.external) {
            node.phase.revoke();
            self.registry.owners.insert(id, node);
            return Ok(());
        }
        let key = node.key.clone();
        let ticket = match self.ticket(&node, OperationKind::Retirement) {
            Ok(t) => t,
            Err(e) => {
                self.registry.owners.insert(id, node);
                return Err(e);
            }
        };
        node.phase.begin_retire();
        let result = {
            let access = Access {
                registry: &self.registry,
                allowed: &node.deps,
                callback: Callback::Operation(ticket),
            };
            host_call(|| {
                node.host
                    .retire(node.spec.props(), node.spec.inputs(), &access)
            })
        };
        match result {
            Ok(Retirement::Ready) => {
                node.operation = None;
                node.phase.retired(Evidence::Complete);
                self.forget_owner(node);
            }
            Ok(Retirement::Pending | Retirement::Awaiting) => {
                node.operation = Some(PendingOperation {
                    ticket,
                    external: result == Ok(Retirement::Awaiting),
                });
                node.phase.retired(Evidence::Pending);
                self.events.push(Event::Pending(key));
                self.registry.owners.insert(id, node);
            }
            Err(error) => {
                node.operation = None;
                node.phase.retired(Evidence::Unknown);
                self.fail_retirement(&node, error);
                self.registry.owners.insert(id, node);
            }
        }
        Ok(())
    }

    fn drain(&mut self, remove: &BTreeSet<u64>, mode: Drain<'_>) -> Result<()> {
        #[cfg(debug_assertions)]
        self.registry.check_readers();
        if remove.is_empty() {
            return Ok(());
        }
        let temporal = self
            .registry
            .owners
            .values()
            .any(|n| !n.retire_after.is_empty());
        let order = if temporal {
            topo(self.retirement_graph(None))?
        } else {
            remove.iter().rev().copied().collect()
        };
        // Every temporal predecessor was already visited. A surviving
        // predecessor only delays a successor selected in this same wave.
        let mut pending = BTreeSet::new();
        for id in order {
            if temporal && !remove.contains(&id) {
                continue;
            }
            let node = &self.registry.owners[&id];
            let authorized = match (&mode, node.phase) {
                (Drain::Withdraw(graph), Phase::ObservationFailed) => {
                    !graph.nodes.contains_key(&node.key)
                }
                (_, Phase::Uncertain) => matches!(mode, Drain::Shutdown),
                _ => true,
            };
            if authorized
                && !self.protected(id)
                && !node.readers.pins_owner()
                && !node
                    .retire_after
                    .iter()
                    .any(|d| self.unknown_at(&d.key) || pending.contains(&d.key))
            {
                self.retire(id)?;
            }
            if temporal {
                if let Some(node) = self.registry.owners.get(&id) {
                    pending.insert(node.key.clone());
                }
            }
        }
        Ok(())
    }

    fn changes(
        &self,
        graph: &Graph,
        waiting: &BTreeSet<Key>,
        owners: impl Iterator<Item = u64> + Clone,
        order: &[Key],
    ) -> Result<BTreeMap<Key, Intent>> {
        let mut changes = BTreeMap::new();
        for id in owners.clone() {
            let n = &self.registry.owners[&id];
            let key = &n.key;
            if self.registry.primary.get(key) != Some(&id) {
                continue;
            }
            let intent = match graph.nodes.get(key) {
                None => Intent::Absent,
                Some(_) if waiting.contains(key) => Intent::Keep,
                Some(_) if self.blocked_intent(key) => Intent::Keep,
                Some(_) if self.stale.contains(key) => Intent::Replace,
                Some(spec) => host_call(|| Ok(spec.diff(n)))?,
            };
            if intent != Intent::Keep {
                changes.insert(key.clone(), intent);
            }
        }
        // Physical binding mismatch matters even if the logical declaration
        // is equal. Strict revisions and affine claims propagate separately.
        loop {
            // Bindings always point to earlier acquisitions. A forward pass
            // closes all downstream edges, regardless of lexical key order.
            // Only a reverse affine claim can require another pass.
            let mut changed = false;
            for id in owners.clone() {
                let node = &self.registry.owners[&id];
                let key = &node.key;
                if self.registry.primary.get(key) != Some(&id) {
                    continue;
                }
                if changes.get(key).is_some_and(|i| i.removes()) || self.blocked_intent(key) {
                    continue;
                }
                if node.deps.iter().any(|b| {
                    self.registry.primary.get(&b.dependency.key) != Some(&b.generation)
                        || self
                            .registry
                            .owners
                            .get(&b.generation)
                            .is_some_and(|n| n.phase.retiring())
                        || match changes.get(&b.dependency.key) {
                            None | Some(Intent::Keep) => false,
                            Some(Intent::Update) => b.dependency.edge.pins_revision(),
                            _ => true,
                        }
                }) {
                    changes.insert(key.clone(), Intent::Replace);
                }
            }
            for key in order {
                let spec = &graph.nodes[key];
                if self.blocked_intent(key)
                    || waiting.contains(key)
                    || (self.registry.primary.contains_key(key)
                        && !changes.get(key).is_some_and(|i| i.removes()))
                {
                    continue;
                }
                for d in spec.deps() {
                    if d.edge == Edge::Consume
                        && self.registry.current(&d.key).is_some_and(|n| n.claimed)
                        && !changes.get(&d.key).is_some_and(|i| i.removes())
                        && !self.blocked_intent(&d.key)
                    {
                        changes.insert(d.key.clone(), Intent::Replace);
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        Ok(changes)
    }

    /// Prepare opt-in replacements while the old publication is valid.
    /// A cancelled candidate is never reused. Two owners per key is a
    /// hard bound, including draining and uncertain generations.
    fn prepare_replacements(
        &mut self,
        graph: &Graph,
        order: &[Key],
        initial: &BTreeMap<Key, Intent>,
    ) -> Result<(BTreeSet<Key>, bool)> {
        let mut waiting = BTreeSet::new();
        let mut touched = false;
        if initial.is_empty() && self.registry.candidates.is_empty() {
            return Ok((waiting, false));
        }
        for key in order {
            if self.blocked_intent(key) {
                continue;
            }
            let candidate = self.registry.candidates.get(key).copied();
            if candidate.is_none() && initial.get(key) != Some(&Intent::Replace) {
                continue;
            }
            let spec = &graph.nodes[key];
            let deps_changing = spec.deps().iter().any(|d| {
                initial.contains_key(&d.key)
                    || waiting.contains(&d.key)
                    || self.available(&d.key).is_none()
            }) || graph.start_after(key).iter().any(|d| {
                initial.contains_key(&d.key)
                    || waiting.contains(&d.key)
                    || self.available(&d.key).is_none()
            });
            if let Some(id) = candidate {
                touched = true;
                let n = &self.registry.owners[&id];
                let obsolete = n.phase.retiring()
                    || spec.diff(n) != Intent::Keep
                    || deps_changing
                    || n.deps.iter().any(|b| {
                        self.registry.primary.get(&b.dependency.key) != Some(&b.generation)
                    });
                if obsolete {
                    self.registry.owners.get_mut(&id).unwrap().phase.revoke();
                    continue;
                }
                self.prepare(id)?;
                if self.publish(id) {
                    continue;
                }
                let node = &self.registry.owners[&id];
                if node.phase == Phase::Prepared && node.policy == Handover::Retained {
                    if let Some(old) = self.registry.primary.get(key).copied() {
                        self.registry.owners.get_mut(&old).unwrap().phase.revoke();
                    }
                }
                waiting.insert(key.clone());
                continue;
            }
            if initial.get(key) != Some(&Intent::Replace)
                || self.stale.contains(key)
                || deps_changing
            {
                continue;
            }
            let Some(old) = self.registry.published(key) else {
                continue;
            };
            if spec.diff(old) != Intent::Replace {
                continue;
            }
            let policy = spec.handover(old);
            if !policy.can_prepare(true)
                || spec
                    .exclusive()
                    .is_some_and(|claim| old.spec.exclusive() == Some(claim))
            {
                continue;
            }
            touched = true;
            if self.unknown_at(key)
                || (self.registry.owners.len() != self.registry.primary.len()
                    && self
                        .registry
                        .owners
                        .values()
                        .filter(|n| n.key == *key)
                        .count()
                        >= 2)
            {
                waiting.insert(key.clone());
                continue;
            }
            if let Some(id) = self.acquire(graph, key, policy, Admission::Candidate)? {
                self.prepare(id)?;
                if self.publish(id) {
                    continue;
                }
                let n = &self.registry.owners[&id];
                if n.phase == Phase::Prepared && policy == Handover::Retained {
                    let old = self.registry.primary[key];
                    self.registry.owners.get_mut(&old).unwrap().phase.revoke();
                }
            }
            waiting.insert(key.clone());
        }
        // Candidates no longer desired cannot publish after late readiness.
        for (key, id) in &self.registry.candidates {
            if !graph.nodes.contains_key(key) {
                self.registry.owners.get_mut(id).unwrap().phase.revoke();
                touched = true;
            }
        }
        Ok((waiting, touched))
    }

    pub(super) fn reconcile(
        &mut self,
        graph: &Graph,
        plan: &Plan,
        desired_changed: bool,
        delta: Option<&Delta>,
    ) -> Result<Status> {
        let desired_order = &plan.order;
        self.events.clear();
        if self.readiness_only
            && !desired_changed
            && self.stale.is_empty()
            && self.faults.is_empty()
        {
            return self.advance(
                graph,
                desired_order,
                BTreeMap::new(),
                BTreeSet::new(),
                false,
            );
        }
        self.readiness_only = false;
        self.registry.hidden.clear();
        self.mask_faults();
        // On a settled graph physical bindings match the previous
        // declarations. Index changes in desired order for acquisition and
        // physical order for invalidation. Mixed epochs use the full graph.
        let sparse = delta.filter(|_| {
            self.faults.is_empty()
                && self.stale.is_empty()
                && self.registry.owners.len() == self.registry.primary.len()
        });
        let affected;
        let mut order = desired_order.as_slice();
        let initial = if let Some(delta) = sparse {
            affected = plan.affected(&delta.keys);
            order = &affected;
            let mut ids: Vec<_> = affected
                .iter()
                .chain(delta.keys.iter().filter(|k| !graph.nodes.contains_key(*k)))
                .filter_map(|k| self.registry.primary.get(k).copied())
                .collect();
            ids.sort_unstable();
            self.changes(graph, &BTreeSet::new(), ids.into_iter(), order)?
        } else {
            self.changes(
                graph,
                &BTreeSet::new(),
                self.registry.owners.keys().copied(),
                order,
            )?
        };
        let (waiting, touched) = self.prepare_replacements(graph, order, &initial)?;
        let changes = if touched {
            self.revoke_invalid();
            order = desired_order;
            self.changes(graph, &waiting, self.registry.owners.keys().copied(), order)?
        } else {
            initial
        };
        let mut remove = BTreeSet::new();
        if sparse.is_some() && !touched {
            for (key, intent) in &changes {
                if intent.removes() {
                    remove.insert(self.registry.primary[key]);
                }
            }
        } else if !changes.is_empty()
            || !self.faults.is_empty()
            || self.registry.owners.len() != self.registry.primary.len()
        {
            for (id, n) in &self.registry.owners {
                let absent = !graph.nodes.contains_key(&n.key);
                let primary = self.registry.primary.get(&n.key) == Some(id);
                let candidate = self.registry.candidates.get(&n.key) == Some(id);
                let failed = self.faults.contains_key(id);
                if absent
                    || ((!failed || !primary)
                        && (n.phase.retiring()
                            || (primary && changes.get(&n.key).is_some_and(|i| i.removes()))))
                    || (!primary && !candidate)
                {
                    remove.insert(*id);
                }
            }
        }
        // Strict readers must leave before in-place update.
        self.drain(&remove, Drain::Withdraw(graph))?;
        remove.retain(|id| self.registry.owners.contains_key(id));
        self.registry.hidden = remove;
        self.mask_faults();
        // Once the removal wave has no surviving owners, adopt policy of
        // the new declaration. Avoid mixing independently validated orders.
        if sparse.is_none_or(|delta| delta.topology)
            && self.registry.hidden.is_empty()
            && self.registry.owners.len() == self.registry.primary.len()
        {
            let mut previous = Vec::new();
            for (id, n) in &mut self.registry.owners {
                let after = graph.retire_after(&n.key);
                if n.retire_after != after {
                    previous.push((*id, std::mem::replace(&mut n.retire_after, after.to_vec())));
                }
            }
            if !previous.is_empty()
                && self
                    .registry
                    .owners
                    .values()
                    .any(|n| !n.retire_after.is_empty())
                && topo(self.retirement_graph(None)).is_err()
            {
                for (id, after) in previous {
                    self.registry.owners.get_mut(&id).unwrap().retire_after = after;
                }
                return Err(Error::new("mixed physical retirement order is cyclic"));
            }
        }
        if !self.registry.candidates.is_empty() {
            let candidates: Vec<_> = self.registry.candidates.values().copied().collect();
            for id in candidates {
                self.publish(id);
            }
        }
        self.advance(graph, order, changes, waiting, sparse.is_some() && !touched)
    }

    fn advance(
        &mut self,
        graph: &Graph,
        desired_order: &[Key],
        changes: BTreeMap<Key, Intent>,
        waiting: BTreeSet<Key>,
        sparse: bool,
    ) -> Result<Status> {
        let readiness_only = changes.is_empty()
            && waiting.is_empty()
            && self.registry.hidden.is_empty()
            && self.registry.owners.len() == self.registry.primary.len()
            && self.faults.is_empty();
        // With no previous owners, each prefix is a subgraph of the
        // already validated desired DAG. Only mixed epochs need rechecking.
        let admission = if self.registry.owners.is_empty() {
            Admission::Fresh
        } else {
            Admission::Mixed
        };
        let mut blocked = waiting;
        let mut pending = None;
        for key in desired_order {
            if self.blocked_intent(key) {
                // A disjoint candidate failure may leave a valid old
                // publication for existing consumers, but not new intent.
                blocked.insert(key.clone());
                continue;
            }
            if let Some(id) = self.registry.primary.get(key).copied() {
                let node = &self.registry.owners[&id];
                if node.phase.retiring() || self.registry.hidden.contains(&id) {
                    pending.get_or_insert_with(|| key.clone());
                    continue;
                }
                // A retained healthy owner is independent of order-only
                // startup predicates after publication.
                let intent = changes.get(key).copied().unwrap_or(Intent::Keep);
                if node.phase.published() && intent == Intent::Keep {
                    continue;
                }
                if !self.ready_for(graph, key, &blocked) {
                    if node.phase.published() {
                        blocked.insert(key.clone());
                    }
                    pending.get_or_insert_with(|| key.clone());
                    continue;
                }
                if intent == Intent::Update && node.phase.published() {
                    if self.protected(id) || node.readers.pins_revision() {
                        blocked.insert(key.clone());
                        pending.get_or_insert_with(|| key.clone());
                        continue;
                    }
                    let mut old = self.registry.owners.remove(&id).unwrap();
                    let result = old
                        .revision
                        .checked_add(1)
                        .ok_or_else(|| Error::new("revision exhausted"))
                        .and_then(|revision| {
                            host_call(|| graph.nodes[key].clone().update(&mut old, &self.registry))
                                .map(|()| old.revision = revision)
                        });
                    let failed = result.is_err();
                    if let Err(error) = result {
                        old.phase = Phase::Uncertain;
                        self.fail("update", key, id, error);
                        blocked.insert(key.clone());
                    } else {
                        self.events.push(Event::Update(key.clone()));
                    }
                    self.registry.owners.insert(id, old);
                    if failed {
                        self.revoke_invalid();
                    }
                } else {
                    self.prepare(id)?;
                    self.publish(id);
                }
            } else {
                if self.unknown_at(key)
                    || (self.registry.owners.len() != self.registry.primary.len()
                        && self.registry.owners.values().any(|n| n.key == *key))
                    || !self.ready_for(graph, key, &blocked)
                {
                    pending.get_or_insert_with(|| key.clone());
                    continue;
                }
                if let Some(id) = self.acquire(graph, key, Handover::Exclusive, admission)? {
                    self.prepare(id)?;
                    self.publish(id);
                    self.stale.remove(key);
                }
            }
            if self.registry.published(key).is_none() {
                pending.get_or_insert_with(|| key.clone());
            }
        }
        // A settled delta starts with no outstanding operations. All
        // affected primaries were visited above. Without shadows, removals
        // or failures no untouched owner can have acquired pending work.
        if sparse
            && pending.is_none()
            && blocked.is_empty()
            && self.registry.hidden.is_empty()
            && self.registry.owners.len() == self.registry.primary.len()
            && self.faults.is_empty()
            && self.stale.is_empty()
        {
            return Ok(Status::Stable);
        }
        // Mark descendants of new failures unusable before returning.
        if !self.faults.is_empty() {
            self.revoke_invalid();
            self.mask_faults();
        }
        if let Some(n) = self
            .registry
            .owners
            .values()
            .find(|n| !n.phase.published() || self.registry.hidden.contains(&n.generation))
        {
            pending.get_or_insert_with(|| n.key.clone());
        }
        self.stale.retain(|key| graph.nodes.contains_key(key));
        self.faults.retain(|id, f| {
            f.unknown_owner
                || self.registry.owners.contains_key(id)
                || (f.blocks_intent && graph.nodes.contains_key(&f.key))
        });
        let pending = self
            .registry
            .owners
            .values()
            .find(|n| n.operation.is_some())
            .map(|n| n.key.clone())
            .or(pending);
        self.readiness_only = pending.is_some()
            && readiness_only
            && blocked.is_empty()
            && self.faults.is_empty()
            && self.stale.is_empty()
            && self.registry.owners.len() == self.registry.primary.len();
        Ok(pending.map_or(Status::Stable, Status::Pending))
    }

    pub(super) fn observe(&mut self) -> Result<bool> {
        let mut ids = Vec::with_capacity(self.registry.primary.len());
        if self.registry.owners.len() == self.registry.primary.len() {
            ids.extend(self.registry.owners.keys().copied());
        } else {
            ids.extend(
                self.registry
                    .owners
                    .iter()
                    .filter(|(id, n)| self.registry.primary.get(&n.key) == Some(id))
                    .map(|(id, _)| *id),
            );
        }
        let mut changed = false;
        for id in ids {
            changed |= self.observe_generation(id)?;
        }
        Ok(changed)
    }

    /// Completion is routed to the actual owner, not the currently visible
    /// logical generation. Accept only the exact outstanding external ticket.
    pub(super) fn complete(&mut self, completion: Completion) -> Result<bool> {
        let ticket = completion.operation;
        let Some(node) = self.registry.owners.get(&ticket.generation) else {
            return Ok(false);
        };
        if node.key.app != ticket.app
            || !node
                .operation
                .is_some_and(|p| p.external && p.ticket == ticket)
        {
            return Ok(false);
        }
        let mut node = self.registry.owners.remove(&ticket.generation).unwrap();
        node.operation = None;
        match (ticket.kind, completion.evidence) {
            (OperationKind::Readiness, Ok(())) => {
                node.phase.ready(Evidence::Complete);
                self.registry.owners.insert(ticket.generation, node);
            }
            (OperationKind::Retirement, Ok(())) => {
                node.phase.retired(Evidence::Complete);
                self.forget_owner(node);
            }
            (OperationKind::Readiness, Err(error)) => {
                node.phase.ready(Evidence::Unknown);
                self.fail_preparation(&node, error);
                self.registry.owners.insert(ticket.generation, node);
            }
            (OperationKind::Retirement, Err(error)) => {
                node.phase.retired(Evidence::Unknown);
                self.fail_retirement(&node, error);
                self.registry.owners.insert(ticket.generation, node);
            }
        }
        self.revoke_invalid();
        self.mask_faults();
        Ok(true)
    }

    pub fn shutdown(&mut self) -> Result<Status> {
        let status = self.close_step(true)?;
        self.fault().cloned().map_or(Ok(status), Err)
    }

    pub(super) fn close_step(&mut self, explicit: bool) -> Result<Status> {
        self.events.clear();
        self.readiness_only = false;
        // A fault mask can include tombstones after a completion. Only
        // physical owners (including shadows and candidates) can retire.
        let remove: BTreeSet<_> = self.registry.owners.keys().copied().collect();
        self.registry.hidden = remove.clone();
        self.mask_faults();
        self.drain(
            &remove,
            if explicit {
                Drain::Shutdown
            } else {
                Drain::Continue
            },
        )?;
        self.faults
            .retain(|id, f| f.unknown_owner || self.registry.owners.contains_key(id));
        if self.retirement_certified() {
            self.stale.clear();
            self.registry.hidden.clear();
            return Ok(Status::Stable);
        }
        Ok(self
            .registry
            .owners
            .values()
            .find(|n| n.operation.is_some())
            .or_else(|| self.registry.owners.values().next())
            .map_or(Status::Stable, |n| Status::Pending(n.key.clone())))
    }

    fn available(&self, key: &Key) -> Option<&Mounted> {
        self.registry
            .published(key)
            .filter(|n| !self.registry.hidden.contains(&n.generation))
    }
    pub(super) fn run_task<R: Task>(&mut self, reference: &Ref<R>) -> Result<R::Output> {
        let key = &reference.key;
        let node = self
            .available(key)
            .ok_or_else(|| Error::new("task unavailable"))?;
        if node.spec.kind() != TypeId::of::<R>() || node.invoked {
            return Err(Error::new("task unavailable or already invoked"));
        }
        let id = node.generation;
        let mut node = self.registry.owners.remove(&id).unwrap();
        node.invoked = true;
        let result = host_call(|| {
            let task = node
                .host
                .any_mut()
                .downcast_mut::<R>()
                .ok_or_else(|| Error::new("wrong task type"))?;
            task.run(
                typed(node.spec.props())?,
                typed(node.spec.inputs())?,
                &Access {
                    registry: &self.registry,
                    allowed: &node.deps,
                    callback: Callback::Live,
                },
            )
        });
        if let Err(e) = &result {
            node.phase = Phase::Uncertain;
            self.fail("task", key, id, e.clone());
        }
        self.registry.owners.insert(id, node);
        self.revoke_invalid();
        result
    }
    pub fn stamp<R: Resource>(&self, reference: &Ref<R>) -> Result<Stamp> {
        self.get(reference)?;
        let n = self.available(&reference.key).unwrap();
        Ok(Stamp {
            key: reference.key.clone(),
            generation: n.generation,
            revision: n.revision,
        })
    }
    pub fn is_current(&self, stamp: &Stamp) -> bool {
        self.available(&stamp.key)
            .is_some_and(|n| n.generation == stamp.generation && n.revision == stamp.revision)
    }
    pub(super) fn observe_at(&mut self, stamp: &Stamp) -> Result<Option<bool>> {
        if !self.is_current(stamp) {
            return Ok(None);
        }
        self.observe_generation(stamp.generation).map(Some)
    }
    fn observe_generation(&mut self, id: u64) -> Result<bool> {
        let n = &self.registry.owners[&id];
        if !n.phase.published() || self.registry.hidden.contains(&id) {
            return Ok(false);
        }
        let result = host_call(|| {
            n.host.observe(
                n.spec.props(),
                n.spec.inputs(),
                &Access {
                    registry: &self.registry,
                    allowed: &n.deps,
                    callback: Callback::Live,
                },
            )
        });
        match result {
            Ok(Health::Current) => Ok(false),
            Ok(Health::Replace) => {
                self.stale.insert(n.key.clone());
                Ok(true)
            }
            Err(e) => {
                let key = n.key.clone();
                // Observation failed before retirement was attempted. Revoke
                // admission immediately, but let withdrawal request the first
                // retirement. An uncertain retirement still requires shutdown.
                self.registry.owners.get_mut(&id).unwrap().phase = Phase::ObservationFailed;
                self.fail("observe", &key, id, e);
                self.revoke_invalid();
                Ok(true)
            }
        }
    }
    pub fn get<R: Resource>(&self, reference: &Ref<R>) -> Result<&R> {
        self.available(&reference.key)
            .and_then(|n| n.host.any().downcast_ref::<R>())
            .ok_or_else(|| Error::new(format!("resource unavailable {}", reference.key)))
    }
}
impl Drop for Runtime {
    fn drop(&mut self) {
        for (_, node) in std::mem::take(&mut self.registry.owners) {
            std::mem::forget(node);
        }
    }
}
