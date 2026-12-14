//! Immutable declarations, graph validation and dependency ordering.
use crate::{Error, Result, Access, Dependency, Key, Resource, Handover, ExclusiveKey};
use crate::resource::{Callback, Edge, Mounted, Binding, Registry};
use crate::model::{Intent, Phase};
use std::{any::{Any, TypeId}, collections::{BTreeMap, BTreeSet}, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct OrderRef { pub(super) key: Key, pub(super) kind: TypeId }
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Lifecycle { pub(super) start_after: Vec<OrderRef>, pub(super) retire_after: Vec<OrderRef> }

pub(super) trait Declaration {
    fn as_any(&self) -> &dyn Any;
    fn same_values(&self, other: &dyn Declaration) -> bool;
    fn props(&self) -> &dyn Any;
    fn inputs(&self) -> &dyn Any;
    fn kind(&self) -> TypeId;
    fn deps(&self) -> &[Dependency];
    fn diff(&self, old: &Mounted) -> Intent;
    fn handover(&self, old: &Mounted) -> Handover;
    fn exclusive(&self) -> Option<ExclusiveKey>;
    fn mount(self: Rc<Self>, key: Key, graph: &Registry, deps: &[Binding], retire_after: &[OrderRef]) -> Result<Mounted>;
    fn update(self: Rc<Self>, old: &mut Mounted, graph: &Registry) -> Result<()>;
}
pub(super) struct Spec<R: Resource> { pub(super) props: R::Props, pub(super) inputs: R::Inputs, pub(super) deps: Vec<Dependency>, pub(super) exclusive: Option<ExclusiveKey> }
impl<R: Resource> Declaration for Spec<R> {
    fn as_any(&self) -> &dyn Any { self }
    fn same_values(&self, other: &dyn Declaration) -> bool {
        other.as_any().downcast_ref::<Self>().is_some_and(|o|
            self.props == o.props && self.inputs == o.inputs)
    }
    fn props(&self) -> &dyn Any { &self.props }
    fn inputs(&self) -> &dyn Any { &self.inputs }
    fn kind(&self) -> TypeId { TypeId::of::<R>() }
    fn deps(&self) -> &[Dependency] { &self.deps }
    fn diff(&self, old: &Mounted) -> Intent {
        if old.spec.exclusive() != self.exclusive() { return Intent::Replace; }
        if old.phase.retiring() || old.spec.kind() != self.kind() { return Intent::Replace; }
        // A memoized component shares its immutable declaration with the owner.
        if old.spec.as_any().downcast_ref::<Self>().is_some_and(|spec| std::ptr::eq(self, spec)) {
            return Intent::Keep;
        }
        if old.spec.inputs().downcast_ref::<R::Inputs>() != Some(&self.inputs) || !old.deps.iter().map(|b| &b.dependency).eq(self.deps.iter()) {
            return Intent::Replace;
        }
        let previous = old.spec.props().downcast_ref::<R::Props>().expect("internal type invariant");
        if previous == &self.props { Intent::Keep } else if !old.phase.published() { Intent::Replace } else {
            if R::UPDATE.is_some_and(|update| (update.accepts)(previous, &self.props)) {
                Intent::Update
            } else { Intent::Replace }
        }
    }
    fn exclusive(&self) -> Option<ExclusiveKey> { self.exclusive }
    fn handover(&self, old: &Mounted) -> Handover {
        if old.spec.kind() != self.kind() { return Handover::Exclusive; }
        R::handover(old.spec.props().downcast_ref::<R::Props>().expect("internal type invariant"), &self.props)
    }
    fn mount(self: Rc<Self>, key: Key, graph: &Registry, deps: &[Binding], retire_after: &[OrderRef]) -> Result<Mounted> {
        let retire_after = retire_after.to_vec();
        let host = R::mount(&self.props, &self.inputs, &Access { registry: graph, allowed: deps, callback: Callback::Mount })?;
        Ok(Mounted { key, spec: self, deps: vec![], readers: Default::default(),
            host: Box::new(host), phase: Phase::acquired(), generation: 0, revision: 0, claimed: false, invoked: false, retire_after, operation: None, policy: Handover::Exclusive })
    }
    fn update(self: Rc<Self>, old: &mut Mounted, graph: &Registry) -> Result<()> {
        let host = old.host.any_mut().downcast_mut::<R>().expect("internal type invariant");
        (R::UPDATE.expect("update intent requires a writer").apply)(host, &self.props, &self.inputs, &Access { registry: graph, allowed: &old.deps, callback: Callback::Live })?;
        old.spec = self;
        Ok(())
    }
}

#[derive(Default, Clone)]
pub(super) struct Graph {
    pub(super) nodes: BTreeMap<Key, Rc<dyn Declaration>>,
    pub(super) occupied: BTreeSet<Key>,
    // A relation on public capabilities, independent of declaration-tree
    // containment. It never grants a native borrow.
    orders: BTreeMap<Key, (TypeId, Lifecycle)>,
}
/// Preserves the exact seeds of a declaration change through validation.
#[derive(Default)]
pub(super) struct Delta {
    pub topology: bool,
    pub keys: Vec<Key>,
}

/// Cached with the validated order. Order-only edges constrain scheduling
/// but never transfer invalidation. An affine claim can propagate backwards.
#[derive(Default)]
pub(super) struct Plan {
    pub order: Vec<Key>,
    index: Invalidation,
}
#[derive(Default)]
struct Invalidation {
    rank: BTreeMap<Key, usize>,
    users: Vec<Vec<usize>>,
}
impl Invalidation {
    fn new(graph: &Graph, order: &[Key]) -> Self {
        let rank: BTreeMap<_, _> = order.iter().cloned().enumerate().map(|(i,k)| (k,i)).collect();
        let mut users = vec![vec![]; order.len()];
        for (i, key) in order.iter().enumerate() {
            for dep in graph.nodes[key].deps() {
                let producer = rank[&dep.key];
                users[producer].push(i);
                if dep.edge == Edge::Consume { users[i].push(producer); }
            }
        }
        Self { rank, users }
    }
}
impl Plan {
    /// Every removed physical reader is either absent or has a changed
    /// binding, so it is already a seed even if its old edge disappeared.
    pub fn affected(&self, seeds: &[Key]) -> Vec<Key> {
        let index = &self.index;
        let mut stack: Vec<_> = seeds.iter().filter_map(|key| index.rank.get(key).copied()).collect();
        let mut seen = BTreeSet::new();
        while let Some(i) = stack.pop() {
            if seen.insert(i) { stack.extend(&index.users[i]); }
        }
        seen.into_iter().map(|i| self.order[i].clone()).collect()
    }
}
impl Graph {
    // Local components own disjoint qualified resource keys. Temporal
    // predicates may also come from an ancestor, so never patch those.
    pub(super) fn same_orders(&self, other: &Self) -> bool { self.orders == other.orders }
    pub(super) fn patch_node(&mut self, id: &Key, next: &Self) {
        if let Some(spec) = next.nodes.get(id) {
            if self.nodes.insert(id.clone(), spec.clone()).is_none() {
                self.occupied.insert(id.clone());
            }
        } else {
            self.nodes.remove(id);
            self.occupied.remove(id);
        }
    }
    pub(super) fn compare(&self, old: &Self) -> Delta {
        let mut delta = Delta { topology: self.orders != old.orders, keys: vec![] };
        let mut previous = old.nodes.iter().peekable();
        for (key, spec) in &self.nodes {
            while let Some((removed, _)) = previous.next_if(|(k, _)| *k < key) {
                delta.topology = true;
                delta.keys.push(removed.clone());
            }
            let Some((_, prior)) = previous.next_if(|(k, _)| *k == key) else {
                delta.topology = true;
                delta.keys.push(key.clone());
                continue;
            };
            if Rc::ptr_eq(spec, prior) { continue; }
            if spec.kind() != prior.kind() || spec.deps() != prior.deps() || spec.exclusive() != prior.exclusive() {
                delta.topology = true;
            } else if spec.same_values(prior.as_ref()) {
                continue;
            }
            delta.keys.push(key.clone());
        }
        for (removed, _) in previous {
            delta.topology = true;
            delta.keys.push(removed.clone());
        }
        delta
    }

    pub(super) fn add_order(&mut self, target: Key, kind: TypeId, mut order: Lifecycle) -> Result<()> {
        if order.start_after.is_empty() && order.retire_after.is_empty() { return Ok(()); }
        let (expected, entry) = self.orders.entry(target).or_insert_with(|| (kind, Lifecycle::default()));
        if *expected != kind { return Err(Error::new("conflicting lifecycle target types")); }
        entry.start_after.append(&mut order.start_after);
        entry.retire_after.append(&mut order.retire_after);
        Ok(())
    }
    pub(super) fn start_after(&self, key: &Key) -> &[OrderRef] {
        self.orders.get(key).map_or(&[], |(_, order)| order.start_after.as_slice())
    }
    pub(super) fn retire_after(&self, key: &Key) -> &[OrderRef] {
        self.orders.get(key).map_or(&[], |(_, order)| order.retire_after.as_slice())
    }
    pub(super) fn normalize(&mut self) {
        for (_, order) in self.orders.values_mut() {
            order.start_after.sort();
            order.start_after.dedup();
            order.retire_after.sort();
            order.retire_after.dedup();
        }
    }

    pub(super) fn merge(&mut self, child: &Graph) -> Result<()> {
        if child.occupied.iter().any(|key| self.occupied.contains(key)) {
            return Err(Error::new("duplicate component subtree identity"));
        }
        self.occupied.extend(child.occupied.iter().cloned());
        self.nodes.extend(child.nodes.iter().map(|(k,n)| (k.clone(), n.clone())));
        for (key, (kind, order)) in &child.orders {
            self.add_order(key.clone(), *kind, order.clone())?;
        }
        Ok(())
    }
    pub(super) fn order(&self) -> Result<Plan> {
        let mut claims = BTreeSet::new();
        let mut exclusive = BTreeSet::new();
        for (key, (kind, _)) in &self.orders {
            let target = self.nodes.get(key).ok_or_else(|| Error::new(format!("missing lifecycle target {key}")))?;
            if target.kind() != *kind { return Err(Error::new(format!("wrong lifecycle target type {key}"))); }
        }
        for (key, node) in &self.nodes {
            if node.exclusive().is_some_and(|claim| !exclusive.insert(claim)) {
                return Err(Error::new(format!("conflicting exclusive physical claims at {key}")));
            }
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
            for d in self.start_after(key).iter().chain(self.retire_after(key)) {
                let target = self.nodes.get(&d.key)
                    .ok_or_else(|| Error::new(format!("{key}: missing lifecycle predecessor {}", d.key)))?;
                if target.kind() != d.kind {
                    return Err(Error::new(format!("{key}: wrong lifecycle predecessor type {}", d.key)));
                }
            }
        }
        let order = topo(self.nodes.iter().map(|(k,n)| (k.clone(),
            n.deps().iter().map(|d| d.key.clone())
                .chain(self.start_after(k).iter().map(|d| d.key.clone())).collect())).collect())?;
        if self.orders.values().any(|(_,order)| !order.retire_after.is_empty()) {
            topo(retirement_edges(self.nodes.iter().map(|(k,n)|
                (k, n.deps(), self.retire_after(k)))))
                .map_err(|e| Error::new(format!("retirement graph: {e}")))?;
        }
        Ok(Plan { index: Invalidation::new(self, &order), order })
    }
}

/// Invert only real native dependencies. Explicit retirement constraints are
/// already in retirement direction. Missing hosts are normal after partial
/// startup; the induced subgraph contains only the actual owners.
pub(super) fn retirement_edges<'a>(nodes: impl Iterator<Item=(&'a Key, &'a [Dependency], &'a [OrderRef])>)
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

pub(super) fn topo<K: Ord + Clone + std::fmt::Display>(edges: BTreeMap<K, Vec<K>>) -> Result<Vec<K>> {
    let mut indegree = BTreeMap::new();
    let mut outgoing: BTreeMap<K, Vec<K>> = BTreeMap::new();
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
