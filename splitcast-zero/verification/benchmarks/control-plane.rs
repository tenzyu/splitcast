use splitcast_zero_reactive::*;
use std::{cell::Cell, hint::black_box, time::Instant};
#[cfg(count_alloc)]
use std::alloc::{GlobalAlloc, Layout, System};
#[cfg(count_alloc)]
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
#[cfg(count_alloc)]
static CALLS: AtomicU64 = AtomicU64::new(0);
#[cfg(count_alloc)]
static BYTES: AtomicU64 = AtomicU64::new(0);
#[cfg(count_alloc)]
struct Meter;
#[cfg(count_alloc)]
unsafe impl GlobalAlloc for Meter {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed); BYTES.fetch_add(l.size() as u64, Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) { unsafe { System.dealloc(p,l) } }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, n: usize) -> *mut u8 {
        CALLS.fetch_add(1, Relaxed); BYTES.fetch_add(n as u64, Relaxed);
        unsafe { System.realloc(p,l,n) }
    }
}
#[cfg(count_alloc)]
#[global_allocator]
static ALLOC: Meter = Meter;
fn counters() -> (u64,u64) {
    #[cfg(count_alloc)] { (CALLS.load(Relaxed), BYTES.load(Relaxed)) }
    #[cfg(not(count_alloc))] { (0,0) }
}
thread_local! { static BLOCK: Cell<bool> = const { Cell::new(false) }; }
#[derive(Clone,Eq,PartialEq)]
struct Deps(Vec<Ref<Host>>);
impl Inputs for Deps {
    fn dependencies(&self)->Vec<Dependency> { self.0.iter().flat_map(|r| r.dependencies()).collect() }
}
struct Host(u64);
impl Resource for Host {
    type Props = u64; type Inputs = Deps;
    fn mount(p:&u64, d:&Deps, a:&Access<'_>)->Result<Self> {
        for r in &d.0 { black_box(a.get(r)?.0); }
        Ok(Self(*p))
    }
    const UPDATE: Option<Update<Self>> = Some(Update {
        accepts: |_, _| true,
        apply: |this, p, _, _| { this.0=black_box(*p); Ok(()) },
    });
    fn ready(&mut self,_:&Self::Props,_:&Self::Inputs,_:&Access<'_>)->Result<Readiness>{
        Ok(if self.0==u64::MAX && BLOCK.with(Cell::get) { Readiness::Pending } else { Readiness::Ready })
    }
    fn retire(&mut self,_:&Self::Props,_:&Self::Inputs,_:&Access<'_>)->Result<Retirement>{Ok(Retirement::Ready)}
}
fn node(s:&mut Scope<'_>, name:&str,p:u64,deps:&[Ref<Host>])->Result<Ref<Host>>{
    s.resource::<Host>(name,p,Deps(deps.to_vec()))
}
struct Capture;
impl Component for Capture {
    type Props=(Ref<Host>,Ref<Host>); type Output=(Ref<Host>,Ref<Host>,Ref<Host>);
    fn render(s:&mut Scope<'_>,(j,p):Self::Props)->Result<Self::Output>{
        let d=node(s,"display",0,&[p])?;
        let a=node(s,"authorization",0,&[d.clone(),j])?;
        let e=node(s,"epoch",u64::MAX,&[a.clone()])?;
        let serial=node(s,"audio-device",0,&[a,e.clone()])?;
        Ok((d,e,serial))
    }
}
struct Encoding;
impl Component for Encoding {
    type Props=(Ref<Host>,Ref<Host>,Ref<Host>); type Output=Ref<Host>;
    fn render(s:&mut Scope<'_>,(d,e,a):Self::Props)->Result<Self::Output>{
        node(s,"native-source",0,&[d,e,a])
    }
}
struct Transport;
impl Component for Transport {
    type Props=(Ref<Host>,Ref<Host>,Ref<Host>); type Output=Ref<Host>;
    fn render(s:&mut Scope<'_>,(v,p,j):Self::Props)->Result<Self::Output>{
        node(s,"connection",0,&[v,p,j])
    }
}
struct Media;
impl Component for Media {
    type Props=(Vec<Ref<Host>>,Ref<Host>,u64); type Output=Ref<Host>;
    fn render(s:&mut Scope<'_>,(deps,a,leaf):Self::Props)->Result<Self::Output>{
        let sender=node(s,"sender",0,&deps)?;
        node(s,"audio-tap",leaf,&[sender,a])
    }
}
fn render(s:&mut Scope<'_>,state:&State<(u64,u64,bool)>)->Result<Option<Ref<Host>>>{
    let (_irrelevant, leaf, enabled)=s.read(state);
    if !enabled { return Ok(None); }
    let j=node(s,"journal",0,&[])?;
    let p=node(s,"peer",0,&[])?;
    let (d,e,a)=s.component::<Capture>("capture",(j.clone(),p.clone()))?;
    let v=s.component::<Encoding>("encoding",(d,e.clone(),a.clone()))?;
    let link=s.component::<Transport>("transport",(v.clone(),p.clone(),j.clone()))?;
    let r=node(s,"recorder",0,&[p.clone()])?;
    let o=node(s,"production",0,&[p])?;
    Ok(Some(s.component::<Media>("media",(vec![v,link,j,e,r,o],a,leaf))?))
}
fn bench(mut f:impl FnMut(u64), name:&str,n:u64) {
    for i in 0..100 { f(i); }
    let mut times=Vec::with_capacity(7);
    let mut counts=Vec::with_capacity(7);
    for _ in 0..7 {
        let a=counters(); let start=Instant::now();
        for i in 0..n { f(black_box(i)); }
        let ns=start.elapsed().as_nanos() as f64/n as f64;
        let b=counters();
        times.push(ns);counts.push(((b.0-a.0) as f64/n as f64,(b.1-a.1) as f64/n as f64));
    }
    times.sort_by(f64::total_cmp);
    println!("{name}\t{}\t{:.2}\t{:.2}\t{:.2}\t{:.2}\t{:.2}",n,times[0],times[3],times[6],counts[3].0,counts[3].1);
}
fn main()->Result<()> {
    println!("case\titerations_per_repeat\tmin_ns\tmedian_ns\tmax_ns\talloc_calls_per_op\tallocated_bytes_per_op");
    let state=State::new((0,0,true));
    let mut app=App::new(|s|render(s,&state));
    app.settle(32)?;
    assert_eq!(app.runtime().mounted_len(),12);
    bench(|_|{black_box(app.flush().unwrap());},"clean_flush",500_000);
    let leaf=app.output().unwrap().as_ref().unwrap().clone();
    bench(|_|{black_box(app.get(&leaf).unwrap().0);},"typed_handle_lookup",200_000);
    bench(|i|{let _=state.set((i,0,true));black_box(app.settle(32).unwrap());},"dirty_identical_graph",3000);
    bench(|i|{let _=state.set((0,i,true));black_box(app.settle(32).unwrap());},"one_leaf_update",3000);
    bench(|_|{black_box(app.poll().unwrap());},"observe_all_healthy",3000);
    bench(|i|{let _=state.set((0,0,i%2==0));black_box(app.settle(32).unwrap());},"toggle_12_nodes",3000);
    app.shutdown()?;
    BLOCK.with(|b|b.set(true));
    let state=State::new((0,0,true));
    let mut pending=App::new(|s|render(s,&state));
    assert!(matches!(pending.settle(32)?,Status::Pending(_)));
    bench(|_|{black_box(pending.settle(32).unwrap());},"pending_readiness_poll",3000);
    pending.shutdown()?;
    BLOCK.with(|b|b.set(false));
    for nodes in [12usize,64,256] {
        let st=State::new(0u64);
        let mut chain=App::new(|s|{
            black_box(s.read(&st));
            let mut prev=None;
            for i in 0..nodes {
                let r=node(s,&format!("node-{i}"),0,&prev.into_iter().collect::<Vec<_>>())?;
                prev=Some(r);
            }
            Ok(prev)
        });
        chain.settle(32)?;
        bench(|i|{st.set(i);black_box(chain.settle(32).unwrap());},&format!("flat_chain_dirty_{nodes}"),if nodes==256{300}else{1000});
        chain.shutdown()?;

        // Rebuild flat declarations to include comparison and validation costs.
        // Only one independent sink changes its props or membership.
        let revision = State::new(Some(0u64));
        let mut sinks = App::new(|s| {
            let root = node(s, "receiver", 0, &[])?;
            for i in 1..nodes {
                node(s, &format!("fixed-{i}"), 0, std::slice::from_ref(&root))?;
            }
            if let Some(value) = s.read(&revision) {
                node(s, "extra", value, &[root])?;
            }
            Ok(())
        });
        sinks.settle(32)?;
        bench(|i| {
            revision.set(Some(i));
            assert_eq!(sinks.flush().unwrap(), Status::Stable);
        }, &format!("sink_value_{nodes}"), 300);
        bench(|i| {
            revision.set((i % 2 == 0).then_some(0));
            assert_eq!(sinks.flush().unwrap(), Status::Stable);
        }, &format!("sink_toggle_{nodes}"), 150);
        sinks.shutdown()?;
    }
    Ok(())
}
