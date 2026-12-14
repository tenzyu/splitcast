//! State writes enqueue the computations that actually read them. A local
//! edit may be committed in place only after proving the outward interface
//! is unchanged and validating any topology edits.
use super::*;

impl<O, F: Fn(&mut Scope<'_>) -> Result<O>> App<F, O> {
    pub(super) fn render_changes(&mut self, dirty: &BTreeSet<Key>) -> Result<Option<Delta>> {
        let mut staged = ComponentStore::new();
        let mut local = StateStore::new();
        // A consumed result can change which siblings the parent declares.
        // Key order is not evaluation order. For a batch, only independently
        // closed leaves can run before evaluating their parent.
        if let Some(graph) = self.desired.as_mut()
            && dirty.iter().all(|k| {
                self.components.get(k).is_some_and(|c| {
                    c.children.is_empty()
                        && (dirty.len() == 1 || c.equal.is_none() || c.output.is::<()>())
                })
            })
        {
            let mut changes = Vec::new();
            let mut isolated = true;
            let mut topology = false;
            for key in dirty {
                let old = &self.components[key];
                for id in &old.states {
                    local.insert(id.clone(), self.states[id].clone());
                }
                let next = evaluate(
                    key,
                    &old.parent,
                    old.props.clone(),
                    &mut Context {
                        queue: &self.queue,
                        states: &mut local,
                        components: &mut staged,
                    },
                    old.evaluate,
                    old.equal,
                )?;
                let delta = next.graph.compare(&old.graph);
                topology |= delta.topology;
                isolated &= next.graph.same_orders(&old.graph)
                    && old.states == next.states
                    && next.children.is_empty()
                    && old
                        .equal
                        .is_none_or(|eq| eq(old.output.as_ref(), next.output.as_ref()));
                changes.push((key, delta.keys));
                staged.insert(key.clone(), next);
            }
            if isolated {
                let mut delta = Delta {
                    topology,
                    keys: vec![],
                };
                // Structural edits still require global validation. Stage that
                // graph separately, so a failed order never touches live caches.
                if topology {
                    let mut candidate = graph.clone();
                    for (key, keys) in &changes {
                        for id in keys {
                            candidate.patch_node(id, &staged[*key].graph);
                        }
                    }
                    self.plan = candidate.order()?;
                    self.validations += 1;
                    *graph = candidate;
                }
                for (key, keys) in changes {
                    let next = &staged[key];
                    for id in keys {
                        if !topology {
                            graph.patch_node(&id, &next.graph);
                        }
                        // Ancestors cache flattened snapshots for future root
                        // edits. Patch the changed slot along its path only.
                        let mut parent = next.parent.clone();
                        while let Some(entry) = self.components.get_mut(&parent) {
                            let cache = Rc::make_mut(entry);
                            cache.graph.patch_node(&id, &next.graph);
                            parent = cache.parent.clone();
                        }
                        delta.keys.push(id);
                    }
                }
                for (key, next) in staged {
                    self.components.insert(key, next);
                }
                return Ok(Some(delta));
            }
        }
        // A parent can branch on a child's result. Rebuild the composition
        // transactionally and reuse any child already evaluated above.
        let mut components = self.components.clone();
        for key in dirty {
            let mut current = key;
            while components.remove(current).is_some() {
                current = &self.components[current].parent;
            }
        }
        components.extend(staged);
        let mut states = self.states.clone();
        states.extend(local);
        let mut graph = Graph::default();
        let mut seen = BTreeSet::new();
        let mut children = BTreeSet::new();
        let path = Key {
            app: self.id,
            path: Rc::from(""),
            lineage: Rc::new(vec![]),
        };
        let (output, root) = track(&path, &self.queue, || {
            (self.render)(&mut Scope {
                path: path.clone(),
                graph: &mut graph,
                queue: &self.queue,
                states: &mut states,
                seen_states: &mut seen,
                components: &mut components,
                seen_components: &mut children,
            })
        })?;
        graph.normalize();
        let delta = self
            .desired
            .as_ref()
            .filter(|old| old.nodes.is_empty() == graph.nodes.is_empty())
            .map(|old| graph.compare(old));
        if delta.as_ref().is_none_or(|d| d.topology) {
            self.plan = graph.order()?;
            self.validations += 1;
        }
        states.retain(|k, _| seen.contains(k));
        components.retain(|k, _| children.contains(k));
        self.states = states;
        self.components = components;
        self.output = Some(output);
        self.root = Some(root);
        self.desired = Some(graph);
        self.renders += 1;
        Ok(delta)
    }
}
