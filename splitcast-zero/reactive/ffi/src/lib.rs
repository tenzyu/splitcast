//! Foreign host binding for the same Rust reconciliation graph.
//! Synchronous, one-shot graph on the calling thread; no interpreter or worker.
use splitcast_zero_reactive::{Access, App, Dependency, Error, Health, Inputs, Readiness, Ref,
    Resource, Result, Retirement, Scope, Status};
use std::panic::{catch_unwind, AssertUnwindSafe};

type Callback = extern "C" fn(usize, u32, u32) -> i32;
#[derive(Clone)]
struct Props { context: usize, id: u32, callback: Callback }
impl PartialEq for Props {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.context == other.context
            && std::ptr::fn_addr_eq(self.callback, other.callback)
    }
}
impl Eq for Props {}
#[derive(Clone, PartialEq, Eq)]
struct Edges(Vec<Ref<Foreign>>);
impl Inputs for Edges {
    fn dependencies(&self) -> Vec<Dependency> {
        self.0.iter().flat_map(Inputs::dependencies).collect()
    }
}
struct Foreign { started: bool }
fn invoke(p: &Props, phase: u32) -> Result<i32> {
    match (p.callback)(p.context, p.id, phase) {
        value @ (0 | 1) => Ok(value),
        _ => Err(Error::new(format!("foreign node {} phase {phase} failed", p.id))),
    }
}
impl Resource for Foreign {
    type Props = Props;
    type Inputs = Edges;
    fn mount(_: &Props, inputs: &Edges, a: &Access<'_>) -> Result<Self> {
        for input in &inputs.0 { a.get(input)?; }
        Ok(Self { started: false })
    }
    fn ready(&mut self, p: &Props, _: &Edges, _: &Access<'_>) -> Result<Readiness> {
        if !self.started {
            self.started = true;
            if invoke(p, 0)? != 0 { return Err(Error::new("foreign mount must publish an owner")); }
        }
        Ok(if invoke(p, 1)? == 0 { Readiness::Ready } else { Readiness::Pending })
    }
    fn observe(&self, p: &Props, _: &Edges, _: &Access<'_>) -> Result<Health> {
        // External observation may fail, but may not trigger an automatic
        // replacement of foreign resources in this one-shot binding.
        if invoke(p, 2)? != 0 { return Err(Error::new("foreign resource changed")); }
        Ok(Health::Current)
    }
    fn retire(&mut self, p: &Props, _: &Edges, _: &Access<'_>) -> Result<Retirement> {
        Ok(if !self.started || invoke(p, 3)? == 0 { Retirement::Ready } else { Retirement::Pending })
    }
}
type Render = Box<dyn Fn(&mut Scope<'_>) -> Result<()>>;
pub struct Graph(App<Render, ()>);

fn make_graph(edges: Vec<Vec<u32>>, context: usize, callback: Callback) -> Graph {
    let render: Render = Box::new(move |s| {
        for (id, deps) in edges.iter().enumerate() {
            let inputs = deps.iter().map(|d| s.reference::<Foreign>(&format!("r{d}")))
                .collect::<Result<Vec<_>>>()?;
            s.resource::<Foreign>(&format!("r{id}"), Props { context, id: id as u32, callback }, Edges(inputs))?;
        }
        Ok(())
    });
    Graph(App::new(render))
}
/// # Safety
/// Offsets contains count+1 initialized size_t entries, deps contains
/// dep_count initialized u32 entries. All pointers remain valid for this call.
/// Callback must remain live until graph destruction, never reenter the graph,
/// never unwind across the ABI, and execute only on the creating thread.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_graph_new(count: usize, offsets: *const usize, deps: *const u32,
    dep_count: usize, context: usize, callback: Option<Callback>) -> *mut Graph {
    let Some(callback) = callback else { return std::ptr::null_mut(); };
    if count == 0 || count > 1024 || dep_count > 65536 || offsets.is_null()
        || (dep_count > 0 && deps.is_null()) { return std::ptr::null_mut(); }
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: caller provides initialized, bounded arrays; copy before return.
        let offsets = unsafe { std::slice::from_raw_parts(offsets, count + 1) };
        let deps = if dep_count == 0 { &[] } else {
            unsafe { std::slice::from_raw_parts(deps, dep_count) }
        };
        if offsets[0] != 0 || offsets[count] != dep_count
            || offsets.windows(2).any(|w| w[0] > w[1] || w[1] > dep_count)
            || deps.iter().any(|d| *d as usize >= count) { return std::ptr::null_mut(); }
        let edges = offsets.windows(2).map(|w| deps[w[0]..w[1]].to_vec()).collect();
        Box::into_raw(Box::new(make_graph(edges, context, callback)))
    })).unwrap_or(std::ptr::null_mut())
}
/// # Safety
/// Live exclusive graph, called on its creating thread. No callback may reenter.
/// op: 0 settle, 1 observe, 2 shutdown. Returns 0 stable, 1 pending, -1 error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_graph_step(graph: *mut Graph, op: u32) -> i32 {
    // SAFETY: caller owns graph and serializes access.
    let Some(graph) = (unsafe { graph.as_mut() }) else { return -1; };
    catch_unwind(AssertUnwindSafe(|| {
        match match op {
            0 => graph.0.settle(32),
            1 => graph.0.poll(),
            2 => graph.0.shutdown(),
            _ => return -1,
        } {
            Ok(Status::Stable) => 0,
            Ok(Status::Pending(_)) => 1,
            Err(_) => -1,
        }
    })).unwrap_or(-1)
}
/// # Safety
/// Live graph, not concurrently used. Does not certify retirement.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_graph_mounted(graph: *const Graph) -> usize {
    unsafe { graph.as_ref() }.map_or(0, |g| g.0.runtime().mounted_len())
}
/// # Safety
/// Exactly one call for an allocated graph; no callbacks thereafter.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_graph_free(graph: *mut Graph) {
    if !graph.is_null() {
        // SAFETY: caller transfers the unique allocation back.
        drop(unsafe { Box::from_raw(graph) });
    }
}
