use splitcast_zero_reactive::*;
use std::{cell::{Cell, RefCell}, net::{SocketAddr, UdpSocket}};

thread_local! {
    static TRACE: RefCell<Vec<String>> = const { RefCell::new(vec![]) };
    static ID: Cell<u32> = const { Cell::new(0) };
    static BLOCK: Cell<bool> = const { Cell::new(false) };
    static PANIC: Cell<bool> = const { Cell::new(false) };
}
fn note(s: impl Into<String>) { TRACE.with(|t| t.borrow_mut().push(s.into())); }
fn trace() -> Vec<String> { TRACE.with(|t| std::mem::take(&mut *t.borrow_mut())) }
fn id() -> u32 { ID.with(|i| { let n = i.get()+1; i.set(n); n }) }

#[derive(Clone, Eq, PartialEq)]
struct Settings { device: u32, rate: u32 }
struct Base { id: u32, rate: u32 }
impl Resource for Base {
    type Props = Settings;
    type Inputs = ();
    fn mount(p: &Settings, _: &(), _: &Access<'_>) -> Result<Self> {
        note("base mount"); Ok(Self { id: id(), rate: p.rate })
    }
    const UPDATE: Option<Update<Self>> = Some(Update {
        accepts: |old, new| old.device == new.device,
        apply: |this, p, _, _| {
            note("base update"); this.rate = p.rate; Ok(())
        },
    });
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        note("base retire"); Ok(Retirement::Ready)
    }
}
impl Drop for Base { fn drop(&mut self) { note("base drop"); } }

struct Leaf { id: u32, parent_id: u32, parent: Ref<Base> }
impl Resource for Leaf {
    type Props = ();
    type Inputs = Ref<Base>;
    fn mount(_: &(), parent: &Ref<Base>, a: &Access<'_>) -> Result<Self> {
        note("leaf mount"); Ok(Self { id: id(), parent_id: a.get(parent)?.id, parent: parent.clone() })
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, a: &Access<'_>) -> Result<Retirement> {
        assert_eq!(a.get(&self.parent)?.id, self.parent_id);
        if PANIC.with(Cell::get) { panic!("injected retire panic"); }
        if BLOCK.with(Cell::get) {
            note("leaf pending"); Ok(Retirement::Pending)
        } else { note("leaf retire"); Ok(Retirement::Ready) }
    }
}
impl Drop for Leaf { fn drop(&mut self) { note("leaf drop"); } }

struct Capture;
impl Component for Capture {
    type Props = Settings;
    type Output = Ref<Base>;
    fn render(s: &mut Scope<'_>, p: Settings) -> Result<Self::Output> {
        s.resource::<Base>("device", p, ())
    }
}
struct Encoder;
impl Component for Encoder {
    type Props = Ref<Base>;
    type Output = Ref<Leaf>;
    fn render(s: &mut Scope<'_>, p: Ref<Base>) -> Result<Self::Output> {
        s.resource::<Leaf>("encoder", (), p)
    }
}

#[test]
fn reactive_resource_identity_and_transitive_invalidation() -> Result<()> {
    let enabled = State::new(true);
    let settings = State::new(Settings { device: 1, rate: 60 });
    let unrelated = State::new(0);
    let mut app = App::new(|s| {
        if !s.read(&enabled) { return Ok(None); }
        let p = s.read(&settings);
        let capture = s.component::<Capture>("capture", p)?;
        let encoder = s.component::<Encoder>("encoding", capture.clone())?;
        Ok(Some((capture, encoder)))
    });
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(trace(), ["base mount", "leaf mount"]);
    let (base, leaf) = app.output().unwrap().as_ref().unwrap().clone();
    let original_base = app.get(&base)?.id;
    let original_leaf = app.get(&leaf)?.id;
    app.flush()?;
    app.set(&unrelated, 1)?;
    app.set(&settings, settings.get())?;
    assert_eq!(app.render_count(), 1);
    assert!(trace().is_empty());
    assert_eq!(app.get(&base)?.id, original_base);

    app.set(&settings, Settings { device: 1, rate: 30 })?;
    assert_eq!(trace(), ["leaf retire", "leaf drop", "base update", "leaf mount"]);
    assert_eq!(app.get(&base)?.id, original_base);
    assert_eq!(app.get(&base)?.rate, 30);
    assert_ne!(app.get(&leaf)?.id, original_leaf);

    app.set(&settings, Settings { device: 2, rate: 30 })?;
    assert_eq!(trace(), ["leaf retire", "leaf drop", "base retire", "base drop", "base mount", "leaf mount"]);
    assert_ne!(app.get(&base)?.id, original_base);
    assert_eq!(app.get(&leaf)?.parent_id, app.get(&base)?.id);
    app.set(&enabled, false)?;
    assert_eq!(trace(), ["leaf retire", "leaf drop", "base retire", "base drop"]);
    assert_eq!(app.runtime().mounted_len(), 0);
    app.shutdown()?;
    Ok(())
}

#[test]
fn pending_retirement_keeps_dependencies_and_cannot_be_resurrected() -> Result<()> {
    let enabled = State::new(true);
    let mut app = App::new(|s| {
        if !s.read(&enabled) { return Ok(None); }
        let base = s.resource::<Base>("base", Settings { device: 1, rate: 60 }, ())?;
        let leaf = s.resource::<Leaf>("leaf", (), base.clone())?;
        Ok(Some((base, leaf)))
    });
    app.flush()?;
    let (base, leaf) = app.output().unwrap().as_ref().unwrap().clone();
    let old = app.get(&leaf)?.id;
    trace();
    BLOCK.with(|b| b.set(true));
    assert_eq!(app.set(&enabled, false)?, Status::Pending(leaf.key().clone()));
    assert_eq!(app.runtime().mounted_len(), 2);
    assert_eq!(trace(), ["leaf pending"]);
    assert!(app.get(&base).is_err());
    assert_eq!(app.set(&enabled, true)?, Status::Pending(leaf.key().clone()));
    assert_eq!(trace(), ["leaf pending"]);
    BLOCK.with(|b| b.set(false));
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(trace(), ["leaf retire", "leaf drop", "leaf mount"]);
    assert_ne!(app.get(&leaf)?.id, old);
    app.shutdown()?;
    Ok(())
}

struct CounterA;
struct CounterB;
fn counter(s: &mut Scope<'_>) -> Result<(State<u32>, Ref<Base>)> {
    let count = s.state("count", || 0u32)?;
    let rate = s.read(&count);
    let base = s.resource::<Base>("device", Settings { device: 1, rate }, ())?;
    Ok((count, base))
}
impl Component for CounterA {
    type Props = ();
    type Output = (State<u32>, Ref<Base>);
    fn render(s: &mut Scope<'_>, _: ()) -> Result<Self::Output> { counter(s) }
}
impl Component for CounterB {
    type Props = ();
    type Output = (State<u32>, Ref<Base>);
    fn render(s: &mut Scope<'_>, _: ()) -> Result<Self::Output> { counter(s) }
}
#[test]
fn scoped_component_state_is_independent_and_type_keyed() -> Result<()> {
    let flip = State::new(false);
    let show = State::new(true);
    let mut app = App::new(|s| {
        let a = if s.read(&show) {
            Some(if s.read(&flip) { s.component::<CounterB>("left", ())? }
                 else { s.component::<CounterA>("left", ())? })
        } else { None };
        let b = s.component::<CounterA>("right", ())?;
        Ok((a, b))
    });
    app.flush()?;
    let a = app.output().unwrap().0.as_ref().unwrap().clone();
    let b = app.output().unwrap().1.clone();
    app.set(&a.0, 7)?;
    assert_eq!(app.get(&a.1)?.rate, 7);
    assert_eq!(app.get(&b.1)?.rate, 0);
    let right_id = app.get(&b.1)?.id;
    app.set(&flip, true)?;
    let next = app.output().unwrap().0.as_ref().unwrap().clone();
    assert_eq!(next.0.get(), 0);
    assert!(app.get(&a.1).is_err());
    assert_eq!(app.get(&b.1)?.id, right_id);
    app.set(&next.0, 9)?;
    app.set(&show, false)?;
    app.set(&show, true)?;
    assert_eq!(app.output().unwrap().0.as_ref().unwrap().0.get(), 0);
    app.shutdown()?;
    Ok(())
}

struct Recursive;
impl Resource for Recursive {
    type Props = ();
    type Inputs = Ref<Recursive>;
    fn mount(_: &(), _: &Ref<Self>, _: &Access<'_>) -> Result<Self> { panic!("invalid graph mounted") }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { unreachable!() }
}
#[test]
fn invalid_graphs_have_no_host_effects() -> Result<()> {
    let mut cycle = App::new(|s| {
        let a = s.reference::<Recursive>("a")?;
        let b = s.reference::<Recursive>("b")?;
        s.resource::<Recursive>("a", (), b)?;
        s.resource::<Recursive>("b", (), a)?;
        Ok(())
    });
    assert!(cycle.flush().unwrap_err().to_string().contains("cycle"));
    let mut missing = App::new(|s| {
        let dep = s.reference::<Base>("not-there")?;
        s.resource::<Leaf>("leaf", (), dep)?;
        Ok(())
    });
    assert!(missing.flush().unwrap_err().to_string().contains("missing dependency"));
    let mut wrong = App::new(|s| {
        let dep = s.reference::<Base>("base")?;
        let other = s.reference::<Recursive>("base")?;
        s.resource::<Recursive>("base", (), other)?;
        s.resource::<Leaf>("leaf", (), dep)?;
        Ok(())
    });
    assert!(wrong.flush().unwrap_err().to_string().contains("wrong dependency type"));
    let mut duplicate = App::new(|s| {
        s.resource::<Base>("base", Settings { device: 1, rate: 1 }, ())?;
        s.resource::<Base>("base", Settings { device: 2, rate: 1 }, ())?;
        Ok(())
    });
    assert!(duplicate.flush().unwrap_err().to_string().contains("duplicate key"));
    assert!(trace().is_empty());
    Ok(())
}

#[test]
fn forward_reference_and_invalid_render_preserves_committed_graph() -> Result<()> {
    let invalid = State::new(false);
    let mut app = App::new(|s| {
        let base = s.reference::<Base>("z-base")?;
        let leaf = s.resource::<Leaf>("a-leaf", (), base.clone())?;
        if !s.read(&invalid) {
            s.resource::<Base>("z-base", Settings { device: 1, rate: 60 }, ())?;
        }
        Ok((base, leaf))
    });
    app.flush()?;
    assert_eq!(trace(), ["base mount", "leaf mount"]);
    let base = app.output().unwrap().0.clone();
    let old = app.get(&base)?.id;
    assert!(app.set(&invalid, true).is_err());
    assert!(trace().is_empty());
    assert_eq!(app.get(&base)?.id, old);
    app.set(&invalid, false)?;
    assert!(trace().is_empty());
    app.shutdown()?;
    Ok(())
}

#[test]
fn host_panic_does_not_drop_uncertified_resource_or_dependency() -> Result<()> {
    let mut app = App::new(|s| {
        let base = s.resource::<Base>("base", Settings { device: 1, rate: 60 }, ())?;
        s.resource::<Leaf>("leaf", (), base)?;
        Ok(())
    });
    app.flush()?;
    trace();
    PANIC.with(|p| p.set(true));
    assert!(app.shutdown().unwrap_err().to_string().contains("panicked"));
    assert_eq!(app.runtime().mounted_len(), 2);
    assert!(trace().is_empty());
    PANIC.with(|p| p.set(false));
    assert_eq!(app.shutdown()?, Status::Stable);
    assert_eq!(trace(), ["leaf retire", "leaf drop", "base retire", "base drop"]);
    Ok(())
}

struct Bad;
impl Resource for Bad {
    type Props = bool;
    type Inputs = ();
    fn mount(_: &bool, _: &(), _: &Access<'_>) -> Result<Self> { note("bad mount"); Ok(Self) }
    const UPDATE: Option<Update<Self>> = Some(Update {
        accepts: |_, _| true,
        apply: |_, _, _, _| { Err(Error::new("partial update")) },
    });
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { note("bad retire"); Ok(Retirement::Ready) }
}
#[test]
fn failed_update_faults_and_requires_explicit_shutdown() -> Result<()> {
    let prop = State::new(false);
    let mut app = App::new(|s| {
        let p = s.read(&prop);
        s.resource::<Bad>("host", p, ())
    });
    app.flush()?;
    assert!(app.set(&prop, true).is_err());
    assert!(app.runtime().fault().is_some());
    assert_eq!(app.runtime().mounted_len(), 1);
    assert!(app.set(&prop, false).is_err());
    app.shutdown()?;
    assert_eq!(trace(), ["bad mount", "bad retire"]);
    Ok(())
}

struct Sneaky;
impl Resource for Sneaky {
    type Props = Ref<Base>;
    type Inputs = ();
    fn mount(p: &Ref<Base>, _: &(), a: &Access<'_>) -> Result<Self> {
        // This fixture has not performed any effect before checking access.
        a.get(p).map_err(|e| Error::rejected(e.to_string()))?; Ok(Self)
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { unreachable!() }
}
#[test]
fn undeclared_host_access_is_rejected() -> Result<()> {
    let mut app = App::new(|s| {
        let base = s.resource::<Base>("a", Settings { device: 1, rate: 60 }, ())?;
        s.resource::<Sneaky>("z", base, ())
    });
    assert!(app.flush().unwrap_err().to_string().contains("undeclared dependency"));
    assert_eq!(app.runtime().mounted_len(), 1);
    app.shutdown()?;
    assert_eq!(trace(), ["base mount", "base retire", "base drop"]);
    Ok(())
}

struct Socket(UdpSocket);
impl Resource for Socket {
    type Props = SocketAddr;
    type Inputs = ();
    fn mount(p: &SocketAddr, _: &(), _: &Access<'_>) -> Result<Self> {
        Ok(Self(UdpSocket::bind(p)?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { Ok(Retirement::Ready) }
}
#[test]
fn real_os_socket_retained_and_released() -> Result<()> {
    let enable = State::new(true);
    let mut app = App::new(|s| {
        if s.read(&enable) {
            Ok(Some(s.resource::<Socket>("socket", "127.0.0.1:0".parse().unwrap(), ())?))
        } else { Ok(None) }
    });
    app.flush()?;
    let reference = app.output().unwrap().as_ref().unwrap().clone();
    let addr = app.get(&reference)?.0.local_addr()?;
    app.flush()?;
    assert_eq!(app.get(&reference)?.0.local_addr()?, addr);
    #[cfg(target_os = "linux")]
    let inode = {
        use std::os::{fd::AsRawFd, unix::fs::MetadataExt};
        std::fs::metadata(format!("/proc/self/fd/{}", app.get(&reference)?.0.as_raw_fd()))?.ino()
    };
    app.set(&enable, false)?;
    #[cfg(target_os = "linux")]
    {
        let target = std::path::PathBuf::from(format!("socket:[{inode}]"));
        assert!(!std::fs::read_dir("/proc/self/fd")?.filter_map(|e| e.ok())
            .filter_map(|e| std::fs::read_link(e.path()).ok()).any(|p| p == target));
    }
    assert_eq!(app.runtime().mounted_len(), 0);
    app.shutdown()?;
    Ok(())
}

#[test]
fn reference_identity_is_application_scoped() -> Result<()> {
    let render = |s: &mut Scope<'_>| s.resource::<Base>("same", Settings { device: 1, rate: 60 }, ());
    let mut a = App::new(render);
    let mut b = App::new(render);
    a.flush()?; b.flush()?;
    let reference = a.output().unwrap().clone();
    assert!(b.get(&reference).is_err());
    a.shutdown()?; b.shutdown()?;
    Ok(())
}

#[test]
fn dropping_unretired_app_does_not_claim_native_completion() -> Result<()> {
    let mut app = App::new(|s| s.resource::<Base>("base", Settings { device: 1, rate: 60 }, ()));
    app.flush()?;
    assert_eq!(trace(), ["base mount"]);
    drop(app);
    assert!(trace().is_empty());
    Ok(())
}

#[test]
fn component_cache_skips_unobserved_siblings() -> Result<()> {
    thread_local! { static RENDERS: RefCell<Vec<u32>> = const { RefCell::new(vec![]) }; }
    struct Child;
    impl Component for Child {
        type Props = u32;
        type Output = State<u32>;
        fn render(s: &mut Scope<'_>, n: u32) -> Result<Self::Output> {
            RENDERS.with(|r| r.borrow_mut().push(n));
            let st = s.state("count", || n)?;
            let rate = s.read(&st);
            s.resource::<Base>("device", Settings { device: 1, rate }, ())?;
            Ok(st)
        }
    }
    let mut app = App::new(|s| Ok((s.component::<Child>("left", 1)?, s.component::<Child>("right", 2)?)));
    app.flush()?;
    assert_eq!(RENDERS.with(|r| std::mem::take(&mut *r.borrow_mut())), [1,2]);
    let left = app.output().unwrap().0.clone();
    app.set(&left, 8)?;
    assert_eq!(RENDERS.with(|r| std::mem::take(&mut *r.borrow_mut())), [1]);
    app.shutdown()?;
    Ok(())
}

thread_local! {
    static READY_GATE: Cell<bool> = const { Cell::new(false) };
    static STALE: Cell<bool> = const { Cell::new(false) };
}
struct AsyncHost { id: u32 }
impl Resource for AsyncHost {
    type Props = ();
    type Inputs = ();
    fn mount(_: &(), _: &(), _: &Access<'_>) -> Result<Self> { note("async mount"); Ok(Self { id: id() }) }
    fn ready(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Readiness> {
        Ok(if READY_GATE.with(Cell::get) { Readiness::Ready } else { Readiness::Pending })
    }
    fn observe(&self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Health> {
        Ok(if STALE.with(|s| s.replace(false)) { Health::Replace } else { Health::Current })
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { note("async retire"); Ok(Retirement::Ready) }
}
struct AsyncChild;
impl Resource for AsyncChild {
    type Props = ();
    type Inputs = Ref<AsyncHost>;
    fn mount(_: &(), dep: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(dep)?; note("child mount"); Ok(Self)
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { note("child retire"); Ok(Retirement::Ready) }
}
#[test]
fn pending_mount_observation_and_dependency_invalidation() -> Result<()> {
    let mut app = App::new(|s| {
        let p = s.resource::<AsyncHost>("parent", (), ())?;
        s.resource::<AsyncChild>("child", (), p.clone())?;
        Ok(p)
    });
    assert!(matches!(app.settle(32)?, Status::Pending(_)));
    assert_eq!(trace(), ["async mount"]);
    assert_eq!(app.runtime().mounted_len(), 1);
    READY_GATE.with(|x| x.set(true));
    assert_eq!(app.settle(32)?, Status::Stable);
    assert_eq!(trace(), ["child mount"]);
    let reference = app.output().unwrap().clone();
    let old = app.get(&reference)?.id;
    STALE.with(|x| x.set(true));
    assert_eq!(app.poll()?, Status::Stable);
    assert_eq!(trace(), ["child retire", "async retire", "async mount", "child mount"]);
    assert_ne!(app.get(&reference)?.id, old);
    app.shutdown()?;
    Ok(())
}

#[test]
fn shutdown_drains_independent_branches_while_dependency_is_blocked() -> Result<()> {
    let mut app = App::new(|s| {
        let base = s.resource::<Base>("base", Settings { device: 1, rate: 60 }, ())?;
        let leaf = s.resource::<Leaf>("leaf", (), base)?;
        s.resource::<Base>("independent", Settings { device: 2, rate: 30 }, ())?;
        Ok(leaf)
    });
    app.flush()?; trace();
    BLOCK.with(|x| x.set(true));
    assert!(matches!(app.shutdown()?, Status::Pending(_)));
    assert_eq!(app.runtime().mounted_len(), 2);
    let t = trace();
    assert_eq!(t.iter().filter(|s| *s == "base retire").count(), 1);
    BLOCK.with(|x| x.set(false));
    app.shutdown()?;
    assert_eq!(trace(), ["leaf retire","leaf drop","base retire","base drop"]);
    Ok(())
}

struct Feedback;
impl Resource for Feedback {
    type Props = (bool, State<bool>);
    type Inputs = ();
    fn mount(p: &Self::Props, _: &(), _: &Access<'_>) -> Result<Self> { p.1.set(!p.0); Ok(Self) }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { Ok(Retirement::Ready) }
}
#[test]
fn commit_feedback_has_bounded_fixed_point() -> Result<()> {
    let state = State::new(false);
    let mut app = App::new(|s| {
        let p = s.read(&state);
        s.resource::<Feedback>("feedback", (p, state.clone()), ())
    });
    assert!(app.settle(5).unwrap_err().to_string().contains("converge"));
    assert_eq!(app.render_count(), 5);
    app.shutdown()?;
    Ok(())
}

#[test]
fn affine_payload_cannot_be_transferred_twice() -> Result<()> {
    let mut t = Transfer::new(String::from("native handle"));
    assert!(t.is_available());
    assert_eq!(t.take()?, "native handle");
    assert!(!t.is_available());
    assert!(t.take().is_err());
    Ok(())
}

struct StableLeaf { id: u32, parent: Ref<Base> }
impl Resource for StableLeaf {
    type Props = ();
    type Inputs = Identity<Base>;
    fn mount(_: &(), p: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        a.get(p.reference())?;
        Ok(Self { id: id(), parent: p.reference().clone() })
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, a: &Access<'_>) -> Result<Retirement> {
        a.get(&self.parent)?; Ok(Retirement::Ready)
    }
}
#[test]
fn identity_dependency_survives_update_but_not_replacement() -> Result<()> {
    let settings = State::new(Settings { device: 1, rate: 60 });
    let mut app = App::new(|s| {
        let p = s.read(&settings);
        let parent = s.resource::<Base>("base", p, ())?;
        s.resource::<StableLeaf>("stable", (), Identity::new(parent))
    });
    app.flush()?;
    let r = app.output().unwrap().clone();
    let old = app.get(&r)?.id;
    app.set(&settings, Settings { device: 1, rate: 30 })?;
    assert_eq!(app.get(&r)?.id, old);
    app.set(&settings, Settings { device: 2, rate: 30 })?;
    assert_ne!(app.get(&r)?.id, old);
    app.shutdown()?;
    Ok(())
}
struct Payload { id: u32, payload: Transfer<u32> }
impl Resource for Payload {
    type Props = ();
    type Inputs = ();
    fn mount(_: &(), _: &(), _: &Access<'_>) -> Result<Self> {
        let id = id(); Ok(Self { id, payload: Transfer::new(id) })
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { Ok(Retirement::Ready) }
}
impl AffineResource for Payload {
    type Payload = u32;
    fn transfer(&self) -> Result<&Transfer<u32>> { Ok(&self.payload) }
}
struct Consumer(u32);
impl Resource for Consumer {
    type Props = u32;
    type Inputs = Consume<Payload>;
    fn mount(_: &u32, p: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        let payload = a.take(p)?;
        assert!(a.take(p).is_err());
        Ok(Self(payload))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> { Ok(Retirement::Ready) }
}
#[test]
fn consumed_generation_refreshes_only_when_needed() -> Result<()> {
    let state = State::new(Some(1u32));
    let mut app = App::new(|s| {
        let p = s.resource::<Payload>("producer", (), ())?;
        let desired = s.read(&state);
        let c = desired.map(|n| s.resource::<Consumer>("consumer", n, Consume::new(p.clone()))).transpose()?;
        Ok((p,c))
    });
    app.flush()?;
    let (p,c) = app.output().unwrap().clone();
    let c = c.unwrap();
    let old = app.get(&p)?.id;
    assert_eq!(app.get(&c)?.0, old);
    app.set(&state, None)?;
    assert_eq!(app.get(&p)?.id, old, "removal alone must not recreate a draining producer");
    app.set(&state, Some(2))?;
    let next = app.get(&p)?.id;
    assert_ne!(next, old);
    assert_eq!(app.get(&c)?.0, next);
    app.set(&state, Some(3))?;
    assert_ne!(app.get(&p)?.id, next);
    app.shutdown()?;
    Ok(())
}
#[test]
fn multiple_affine_consumers_fail_before_mount() {
    let mut app = App::new(|s| {
        let p = s.resource::<Payload>("producer", (), ())?;
        s.resource::<Consumer>("one", 1, Consume::new(p.clone()))?;
        s.resource::<Consumer>("two", 2, Consume::new(p))?;
        Ok(())
    });
    assert!(app.flush().unwrap_err().to_string().contains("multiple affine consumers"));
    assert_eq!(app.runtime().mounted_len(), 0);
}

#[test]
fn exhaust_affine_generation_transitions() -> Result<()> {
    // Every sequence of six commands drawn from absent, prop 1, prop 2,
    // prop 3. The actual runtime must maintain a fresh payload iff needed.
    for mut sequence in 0..4usize.pow(6) {
        let state = State::new(None::<u32>);
        let mut app = App::new(|s| {
            let producer = s.resource::<Payload>("producer", (), ())?;
            let desired = s.read(&state);
            let consumer = desired.map(|n| s.resource::<Consumer>("consumer", n,
                Consume::new(producer.clone()))).transpose()?;
            Ok((producer, consumer))
        });
        app.flush()?;
        let producer = app.output().unwrap().0.clone();
        let mut last = None;
        let mut used = false;
        let mut generation = app.get(&producer)?.id;
        for _ in 0..6 {
            let digit = sequence % 4;
            sequence /= 4;
            let next = (digit != 0).then_some(digit as u32);
            app.set(&state, next)?;
            let id = app.get(&producer)?.id;
            if next.is_some() && next != last && used {
                assert_ne!(id, generation);
            } else {
                assert_eq!(id, generation);
            }
            if let Some(consumer) = &app.output().unwrap().1 {
                assert_eq!(app.get(consumer)?.0, id);
                used = true;
            }
            generation = id;
            last = next;
        }
        app.shutdown()?;
        assert_eq!(app.runtime().mounted_len(), 0);
    }
    Ok(())
}

struct Monitor;
impl Resource for Monitor {
    // The identity is deliberately smuggled in through props.
    type Props = Ref<Base>;
    type Inputs = (Watch<Base>, Watch<Base>);
    fn mount(key: &Self::Props, _: &Self::Inputs, a: &Access<'_>) -> Result<Self> {
        assert!(a.get(key).is_err());
        a.check_dependencies()?;
        note("watch");
        Ok(Self)
    }
    fn retire(&mut self, key: &Self::Props, _: &Self::Inputs, a: &Access<'_>) -> Result<Retirement> {
        assert!(a.get(key).is_err());
        if BLOCK.with(Cell::get) { return Ok(Retirement::Pending); }
        note("unwatch");
        Ok(Retirement::Ready)
    }
}

#[test]
fn monitoring_pins_revision_without_borrow_authority() -> Result<()> {
    let rate = State::new(60);
    let mut app = App::new(|s| {
        let props = Settings { device: 1, rate: s.read(&rate) };
        let base = s.resource::<Base>("base", props, ())?;
        let watch = Watch::new(base.clone());
        s.resource::<Monitor>("monitor", base, (watch.clone(), watch))
    });
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(trace(), ["base mount", "watch"]);
    BLOCK.with(|b| b.set(true));
    assert!(matches!(app.set(&rate, 120)?, Status::Pending(_)));
    assert!(trace().is_empty());
    BLOCK.with(|b| b.set(false));
    assert_eq!(app.flush()?, Status::Stable);
    assert_eq!(trace(), ["unwatch", "base update", "watch"]);
    assert_eq!(app.shutdown()?, Status::Stable);
    assert_eq!(trace(), ["unwatch", "base retire", "base drop"]);
    Ok(())
}
