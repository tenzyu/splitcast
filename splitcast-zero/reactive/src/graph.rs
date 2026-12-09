//! Immutable declarations, graph validation and dependency ordering.
use crate::{Error, Result, Access, Change, Dependency, Key, Resource};
use crate::resource::{Edge, Mounted, MountedGraph};
use std::{any::TypeId, collections::{BTreeMap, BTreeSet}, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct OrderRef { pub(super) key: Key, pub(super) kind: TypeId }
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Lifecycle { pub(super) start_after: Vec<OrderRef>, pub(super) retire_after: Vec<OrderRef> }

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Diff { Keep, Update, Replace }
pub(super) trait Declaration {
    fn kind(&self) -> TypeId;
    fn deps(&self) -> &[Dependency];
    fn lifecycle(&self) -> &Lifecycle;
    fn diff(&self, old: &Mounted) -> Diff;
    fn mount(&self, graph: &MountedGraph) -> Result<Mounted>;
    fn update(&self, old: &mut Mounted, graph: &MountedGraph) -> Result<()>;
}
pub(super) struct Spec<R: Resource> { pub(super) props: R::Props, pub(super) inputs: R::Inputs, pub(super) deps: Vec<Dependency>, pub(super) lifecycle: Lifecycle }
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
            host: Box::new(host), retiring: false, ready: false, claimed: false, invoked: false, retire_after })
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
pub(super) struct Graph { pub(super) nodes: BTreeMap<Key, Rc<dyn Declaration>>, pub(super) occupied: BTreeSet<Key> }
impl Graph {
    pub(super) fn merge(&mut self, child: &Graph) -> Result<()> {
        if child.occupied.iter().any(|key| self.occupied.contains(key)) {
            return Err(Error::new("duplicate component subtree identity"));
        }
        self.occupied.extend(child.occupied.iter().cloned());
        self.nodes.extend(child.nodes.iter().map(|(k,n)| (k.clone(), n.clone())));
        Ok(())
    }
    pub(super) fn order(&self) -> Result<Vec<Key>> {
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

pub(super) fn topo(edges: BTreeMap<Key, Vec<Key>>) -> Result<Vec<Key>> {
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
