//! Declarative composition root for the actual native-ice CLI.
//! Lifecycle edges are inferred from typed resource dependencies. Resources
//! with independent lifetimes remain declared until their completion events.
use super::*;
use splitcast_zero_reactive::{App, Component, Consume, Ref, Resource, Scope, State, Status};
use splitcast_zero_reactive::Result as HostResult;

/// Backend substitution is an ordinary Rust type contract. It does not
/// introduce a second runtime, scheduler, or declaration language.
trait Bindings: Clone + 'static {
    type Journal: Resource<Props = Facts, Inputs = ()>;
    type Peer: Resource<Props = Facts, Inputs = ()>;
    type Display: Resource<Props = Facts, Inputs = Ref<Self::Peer>>;
    type Authorization: Resource<Props = Facts, Inputs = (Ref<Self::Display>, Ref<Self::Journal>)>;
    type Epoch: Resource<Props = Facts, Inputs = Ref<Self::Authorization>>;
    type Serial: Resource<Props = Facts, Inputs = (Ref<Self::Authorization>, Ref<Self::Epoch>)>;
    type Source: Resource<Props = Facts, Inputs = (Ref<Self::Display>, Ref<Self::Epoch>, Ref<Self::Serial>)>;
    type Link: Resource<Props = Facts, Inputs = (Ref<Self::Source>, Ref<Self::Peer>, Ref<Self::Journal>)>;
    type Recorder: Resource<Props = Facts, Inputs = Ref<Self::Peer>>;
    type Production: Resource<Props = Facts, Inputs = Ref<Self::Peer>>;
    type Sender: Resource<Props = Facts, Inputs = (Ref<Self::Source>, Consume<Self::Link>, Ref<Self::Journal>,
        Ref<Self::Epoch>, Option<Ref<Self::Recorder>>, Option<Ref<Self::Production>>)>;
    type Audio: Resource<Props = Facts, Inputs = (Ref<Self::Sender>, Ref<Self::Serial>)>;
}
#[derive(Clone)]
struct Native;
impl Bindings for Native {
    type Journal = JournalHost;
    type Peer = Peer;
    type Display = DisplayHost;
    type Authorization = CaptureHost;
    type Epoch = EpochHost;
    type Serial = AudioSerial;
    type Source = SourceHost;
    type Link = Link;
    type Recorder = RecorderHost;
    type Production = ProductionHost;
    type Sender = SenderHost;
    type Audio = AudioHost;
}

struct CaptureComponent<B: Bindings>(std::marker::PhantomData<B>);
struct CaptureRefs<B: Bindings> {
    epoch: Ref<B::Epoch>,
    serial: Ref<B::Serial>,
    display: Ref<B::Display>,
}
impl<B: Bindings> Clone for CaptureRefs<B> {
    fn clone(&self) -> Self {
        Self { epoch: self.epoch.clone(), serial: self.serial.clone(), display: self.display.clone() }
    }
}
impl<B: Bindings> Component for CaptureComponent<B> {
    type Props = (Facts, Ref<B::Peer>, Ref<B::Journal>);
    type Output = CaptureRefs<B>;
    fn render(s: &mut Scope<'_>, (facts, peer, journal): Self::Props) -> HostResult<Self::Output> {
        let display = s.resource::<B::Display>("display", facts.clone(), peer)?;
        let authorization = s.resource::<B::Authorization>("authorization", facts.clone(), (display.clone(), journal))?;
        let epoch = s.resource::<B::Epoch>("epoch", facts.clone(), authorization.clone())?;
        let serial = s.resource::<B::Serial>("audio-device", facts, (authorization, epoch.clone()))?;
        Ok(CaptureRefs { epoch, serial, display })
    }
}
struct EncodingComponent<B: Bindings>(std::marker::PhantomData<B>);
impl<B: Bindings> Component for EncodingComponent<B> {
    type Props = (Facts, Ref<B::Display>, Ref<B::Epoch>, Ref<B::Serial>);
    type Output = Ref<B::Source>;
    fn render(s: &mut Scope<'_>, (facts, display, epoch, serial): Self::Props) -> HostResult<Self::Output> {
        s.resource::<B::Source>("native-source", facts, (display, epoch, serial))
    }
}
struct TransportComponent<B: Bindings>(std::marker::PhantomData<B>);
impl<B: Bindings> Component for TransportComponent<B> {
    type Props = (Facts, Ref<B::Source>, Ref<B::Peer>, Ref<B::Journal>);
    type Output = Ref<B::Link>;
    fn render(s: &mut Scope<'_>, (facts, source, peer, journal): Self::Props) -> HostResult<Self::Output> {
        s.resource::<B::Link>("connection", facts, (source, peer, journal))
    }
}
struct MediaComponent<B: Bindings>(std::marker::PhantomData<B>);
impl<B: Bindings> Component for MediaComponent<B> {
    type Props = (Facts, Ref<B::Source>, Ref<B::Link>, Ref<B::Journal>, Ref<B::Epoch>,
        Ref<B::Serial>, Option<Ref<B::Recorder>>, Option<Ref<B::Production>>);
    type Output = (Ref<B::Sender>, Ref<B::Audio>);
    fn render(s: &mut Scope<'_>, (facts,source,link,journal,epoch,serial,recorder,production): Self::Props)
        -> HostResult<Self::Output> {
        let sender = s.resource::<B::Sender>("sender", facts.clone(), (source,Consume::new(link),journal,epoch,recorder,production))?;
        let audio = s.resource::<B::Audio>("audio-tap", facts, (sender.clone(),serial))?;
        Ok((sender, audio))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Lifetimes {
    journal: bool, capture: bool, link: bool, recorder: bool, production: bool, media: bool,
}
/// Pure lifetime policy, not a sequence of commands. Completion observations
/// are independent of logical removal. These predicates also describe which
/// resources must continue to exist after the user's streaming intent is false.
fn lifetimes(want: bool, p: Progress, remote: bool, production: bool) -> Lifetimes {
    Lifetimes {
        journal: want || !p.capture_retired,
        capture: p.journal_open && (want || !p.link_retired || !p.recorder_retired),
        link: p.journal_open && (want || !p.sender_retired),
        recorder: remote && p.link_open && (want || !p.link_retired),
        production: production && p.recorder_open && (want || !p.journal_retired),
        media: want && p.link_open && (!production || p.recorder_open),
    }
}

struct RootRefs<B: Bindings> {
    journal: Option<Ref<B::Journal>>,
    epoch: Option<Ref<B::Epoch>>,
    source: Option<Ref<B::Source>>,
    link: Option<Ref<B::Link>>,
    recorder: Option<Ref<B::Recorder>>,
    production: Option<Ref<B::Production>>,
    media: Option<(Ref<B::Sender>, Ref<B::Audio>)>,
}

fn session<B: Bindings>(s: &mut Scope<'_>, intent: &State<bool>, facts: &Facts) -> HostResult<RootRefs<B>> {
    let want = s.read(intent);
    let observed = s.read(&facts.progress);
    let keep = lifetimes(want, observed, facts.remote(), facts.production_backend.is_some());

    let journal = keep.journal.then(|| s.resource::<B::Journal>("journal", facts.clone(), ())).transpose()?;
    let peer = observed.journal_open.then(|| s.resource::<B::Peer>("peer", facts.clone(), ())).transpose()?;

    let capture = if keep.capture {
        Some(s.component::<CaptureComponent<B>>("capture", (
            facts.clone(), peer.clone().ok_or_else(|| splitcast_zero_reactive::Error::new("capture requires peer"))?,
            journal.clone().ok_or_else(|| splitcast_zero_reactive::Error::new("capture requires journal"))?,
        ))?)
    } else { None };

    let source = capture.as_ref().map(|c| s.component::<EncodingComponent<B>>("encoding",
        (facts.clone(), c.display.clone(), c.epoch.clone(), c.serial.clone()))).transpose()?;

    let link = if keep.link {
        Some(s.component::<TransportComponent<B>>("transport", (
            facts.clone(), source.clone().ok_or_else(|| splitcast_zero_reactive::Error::new("transport requires source"))?,
            peer.clone().unwrap(), journal.clone().unwrap(),
        ))?)
    } else { None };

    // Recorder and production have independent ownership from the ICE driver.
    // Startup readiness is observed, not modeled as a false lifetime dependency.
    let recorder = keep.recorder.then(|| s.resource::<B::Recorder>("recorder", facts.clone(), peer.clone().unwrap())).transpose()?;
    let production = keep.production.then(|| s.resource::<B::Production>("production", facts.clone(), peer.clone().unwrap())).transpose()?;

    let media = if keep.media {
        let c = capture.as_ref().unwrap();
        Some(s.component::<MediaComponent<B>>("media", (
            facts.clone(), source.clone().unwrap(), link.clone().unwrap(), journal.clone().unwrap(),
            c.epoch.clone(), c.serial.clone(), recorder.clone(), production.clone(),
        ))?)
    } else { None };

    Ok(RootRefs { journal, epoch: capture.map(|c| c.epoch), source, link, recorder, production, media })
}

/// The only operator entrypoint. Keeps the original physical isolation guard.
/// Signal authority is static because native host declarations are retained.
pub fn run(profile: Profile, mode: Mode, seconds: u64, production_backend: Option<ProductionBackend>, stop: &'static AtomicBool) -> Result<()> {
    ensure!(std::env::var("ZC_ISOLATED_PROBE").as_deref()==Ok("1"), "isolated test only");
    ensure!(!cfg!(debug_assertions), "physical session requires --release");
    let budget = Budget::for_profile(profile, seconds)?;
    ensure!(mode == Mode::Remote || production_backend.is_none(), "production requires remote receiver");

    let facts = Facts::new(budget, mode, production_backend, stop);
    let intent = State::new(true);
    let mut app = App::new(|s| session::<Native>(s, &intent, &facts));

    let result = (|| -> Result<()> {
        // Only readiness events poll a pending host. No per-frame rendering.
        loop {
            match app.settle(32)? {
                Status::Stable => break,
                Status::Pending(_) => {
                    std::thread::sleep(Duration::from_millis(50));
                }
            }
        }
        let refs = app.output().context("missing committed session")?;
        let (sender, audio) = refs.media.as_ref().context("managed media not declared")?;
        let mut live = app.get(sender)?.live.borrow_mut();
        let mut audio = app.get(audio)?.audio.borrow_mut();
        let mut journal = app.get(refs.journal.as_ref().context("journal absent")?)?.journal.borrow_mut();
        let source = app.get(refs.source.as_ref().context("source absent")?)?;
        let epoch = app.get(refs.epoch.as_ref().context("epoch absent")?)?;
        let mut link = app.get(refs.link.as_ref().context("link absent")?)?.inner.borrow_mut();
        let mut recorder = refs.recorder.as_ref().map(|r| app.get(r).map(|r| r.inner.borrow_mut())).transpose()?;
        let mut production = refs.production.as_ref().map(|r| app.get(r).map(|r| r.inner.borrow_mut())).transpose()?;
        live.drive(&facts, source, &mut link, journal.as_mut().context("journal closed")?,
            epoch.epoch()?, audio.as_mut().context("audio closed")?,
            recorder.as_mut().and_then(|r| r.as_mut()), production.as_mut().and_then(|p| p.as_mut()))
    })();
    if let Err(e) = &result { facts.fail("media", format!("{e:#}")); }
    facts.graceful.set(result.is_ok());

    // A single desired-state mutation. Retirement observations emitted by
    // the hosts drive subsequent declarative commits to a fixed point.
    if app.runtime().fault().is_none() && app.output().is_some_and(|r| r.media.is_some()) {
        intent.set(false);
        match app.settle(32) {
            Ok(Status::Stable) => {},
            Ok(Status::Pending(k)) => facts.fail("runtime", format!("retirement pending: {k}")),
            Err(e) => facts.fail("runtime", e),
        }
    }
    // Failed/partial startup is not a successful shutdown. The generic
    // reverse dependency cleanup still visits mounted hosts after a fault.
    match app.shutdown() {
        Ok(Status::Stable) => {},
        Ok(Status::Pending(k)) => facts.fail("runtime", format!("shutdown pending: {k}")),
        Err(e) => facts.fail("runtime", e),
    }

    if app.runtime().mounted_len() != 0 {
        if let Some(capture) = facts.authorization.borrow().upgrade() {
            match capture.try_borrow_mut() {
                Ok(mut capture) => {
                    let result = capture.release();
                    facts.session.borrow_mut().completion.authorization_released =
                        if result.is_ok() { Proof::Verified } else { Proof::Unknown };
                    if let Err(e) = result { facts.fail("authorization", e); }
                }
                Err(_) => facts.fail("authorization", "emergency revocation unavailable: owner borrowed"),
            }
        }
        facts.fail("runtime", "unretired dependency closure quarantined until process exit");
    }

    let (run_id, dir) = facts.identity().context("session journal was not created")?;
    {
        let mut s = facts.session.borrow_mut();
        if stop.load(Ordering::Relaxed) { s.note_operator_stop(); }
        s.cleanup(facts.media_ok());
    }
    let collected = if app.runtime().mounted_len() != 0 {
        // Return promptly to terminate the isolated process; leaked control
        // pipes must close before collecting remote terminal evidence.
        Err(anyhow::anyhow!("unretired host closure; remote evidence collection deferred to offline recovery"))
    } else if let Some(ssh) = facts.ssh.borrow().as_ref() {
        bundle::collect(ssh, &run_id, dir.parent().context("run directory missing")?,
            facts.media_ok() && facts.auth_ok(), production_backend.is_some(), seconds).map(Some)
    } else { Ok(None) };
    if let Err(e) = &collected { facts.fail("remote_evidence", format!("{e:#}")); }
    if let Ok(Some(report)) = &collected {
        let mut s = facts.session.borrow_mut();
        if s.completion.receiver_exit == Proof::Verified {
            s.completion.receiver_playout = if report["receiver_playout"] == true { Proof::Verified } else { Proof::Failed };
        }
        s.completion.recording_verified = if report["recording_verified"] == true { Proof::Verified } else { Proof::Failed };
        if production_backend.is_some() {
            s.completion.production_verified = if s.completion.production_flush == Proof::Verified
                && report["production_verified"] == true { Proof::Verified } else { Proof::Failed };
        }
    }
    let media_ok = facts.media_ok() && facts.auth_ok() && collected.is_ok();
    let evidence_ok = facts.progress.get().journal_retired && !facts.failures.borrow().contains_key("journal");
    let mut report = facts.session.borrow_mut().terminal(evidence_ok, media_ok, &run_id);
    report["profile"] = serde_json::json!(profile.name());
    if !profile.detailed() {
        report["diagnostic_pass"] = serde_json::json!(false);
        report["product_pass"] = report["completion_verified"].clone();
    }
    if let Ok(Some(remote)) = &collected {
        report["audio_signal_observed"] = remote["audio_signal_observed"].clone();
        if production_backend.is_some() {
            report["production_performance_gate"] = remote["production"]["performance_gate"].clone();
        }
    }
    report["failures"] = serde_json::json!({
        "media": facts.failures.borrow().get("media"),
        "authorization": facts.failures.borrow().get("authorization"),
        "journal": facts.failures.borrow().get("journal"),
        "remote_evidence": facts.failures.borrow().get("remote_evidence"),
        "runtime": facts.failures.borrow().get("runtime"),
        "production": facts.failures.borrow().get("production"),
    });
    crate::journal::write_status(&dir, &report)?;
    println!("ZC_SESSION_STATUS {report}");
    if mode == Mode::Remote {
        println!("ZC_RECORDING_REMOTE ~/.local/share/splitcast-zero/runs/{run_id}/recorder/recording.mkv");
    }
    result?;
    collected?;
    ensure!(facts.media_ok() && facts.auth_ok() && evidence_ok && report["completion_verified"] == true,
        "session incomplete: inspect run evidence");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use splitcast_zero_reactive::{Access, Error, Readiness, Retirement};
    use std::cell::{Cell, RefCell};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Role { Journal, Peer, Display, Authorization, Epoch, Serial, Source, Link, Recorder, Production, Sender, Audio }
    use Role::*;
    const ALL: [Role; 12] = [Journal, Peer, Display, Authorization, Epoch, Serial, Source, Link, Recorder, Production, Sender, Audio];
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Event { Mount(Role), Retire(Role), Pending(Role) }
    thread_local! {
        static TRACE: RefCell<Vec<Event>> = const { RefCell::new(vec![]) };
        static FAIL: Cell<Option<Role>> = const { Cell::new(None) };
        static RETIRE_FAIL: Cell<Option<Role>> = const { Cell::new(None) };
        static WAIT_READY: Cell<bool> = const { Cell::new(false) };
        static WAIT_RETIRE: Cell<bool> = const { Cell::new(false) };
    }
    static STOP: AtomicBool = AtomicBool::new(false);
    fn note(e: Event) { TRACE.with(|t| t.borrow_mut().push(e)); }
    fn trace() -> Vec<Event> { TRACE.with(|t| std::mem::take(&mut *t.borrow_mut())) }
    fn reset() {
        trace(); FAIL.with(|x| x.set(None)); RETIRE_FAIL.with(|x| x.set(None)); WAIT_READY.with(|x| x.set(false)); WAIT_RETIRE.with(|x| x.set(false));
    }
    macro_rules! probe {
        ($name:ident, $role:ident, $inputs:ty) => {
            struct $name(Facts);
            impl Resource for $name {
                type Props = Facts;
                type Inputs = $inputs;
                fn mount(p: &Facts, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Self> {
                    if FAIL.with(|f| f.get()) == Some($role) { return Err(Error::new(format!("injected {:?}", $role))); }
                    note(Event::Mount($role));
                    p.mark(|x| match $role {
                        Journal => x.journal_open = true,
                        Link => x.link_open = true,
                        Recorder => x.recorder_open = true,
                        _ => {},
                    });
                    Ok(Self(p.clone()))
                }
                fn ready(&mut self, _: &Access<'_>) -> HostResult<Readiness> {
                    if $role == Epoch && WAIT_READY.with(Cell::get) {
                        note(Event::Pending($role)); Ok(Readiness::Pending)
                    } else { Ok(Readiness::Ready) }
                }
                fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
                    if RETIRE_FAIL.with(Cell::get) == Some($role) {
                        return Err(Error::new(format!("injected retirement {:?}", $role)));
                    }
                    if $role == Sender && WAIT_RETIRE.with(Cell::get) {
                        note(Event::Pending($role)); return Ok(Retirement::Pending);
                    }
                    note(Event::Retire($role));
                    self.0.mark(|x| match $role {
                        Sender => x.sender_retired = true,
                        Link => x.link_retired = true,
                        Recorder => x.recorder_retired = true,
                        Authorization => x.capture_retired = true,
                        Journal => x.journal_retired = true,
                        _ => {},
                    });
                    Ok(Retirement::Ready)
                }
            }
        }
    }
    probe!(J, Journal, ());
    probe!(P, Peer, ());
    probe!(D, Display, Ref<P>);
    probe!(C, Authorization, (Ref<D>, Ref<J>));
    probe!(E, Epoch, Ref<C>);
    probe!(S, Serial, (Ref<C>, Ref<E>));
    probe!(V, Source, (Ref<D>, Ref<E>, Ref<S>));
    probe!(L, Link, (Ref<V>, Ref<P>, Ref<J>));
    probe!(R, Recorder, Ref<P>);
    probe!(O, Production, Ref<P>);
    probe!(T, Sender, (Ref<V>, Consume<L>, Ref<J>, Ref<E>, Option<Ref<R>>, Option<Ref<O>>));
    probe!(A, Audio, (Ref<T>, Ref<S>));
    #[derive(Clone)]
    struct Mock;
    impl Bindings for Mock {
        type Journal = J; type Peer = P; type Display = D; type Authorization = C;
        type Epoch = E; type Serial = S; type Source = V; type Link = L;
        type Recorder = R; type Production = O; type Sender = T; type Audio = A;
    }
    fn facts(mode: Mode, production: bool) -> Facts {
        Facts::new(Budget::new(3).unwrap(), mode, production.then_some(ProductionBackend::Software), &STOP)
    }
    fn before(events: &[Event], a: Event, b: Event) {
        let x = events.iter().position(|e| *e == a).unwrap_or_else(|| panic!("missing {a:?}: {events:?}"));
        let y = events.iter().position(|e| *e == b).unwrap_or_else(|| panic!("missing {b:?}: {events:?}"));
        assert!(x < y, "{a:?} must precede {b:?}: {events:?}");
    }
    #[test]
    fn same_operator_graph_completes_all_three_modes() -> HostResult<()> {
        for (profile, mode, production, count) in [Profile::Diagnostic, Profile::Product].into_iter().flat_map(|profile|
            [(Mode::Loopback, false, 10), (Mode::Remote, false, 11), (Mode::Remote, true, 12)]
                .into_iter().map(move |(m,p,c)| (profile,m,p,c))) {
            reset();
            let f = Facts::new(Budget::for_profile(profile, 3).unwrap(), mode,
                production.then_some(ProductionBackend::Software), &STOP);
            let intent = State::new(true);
            let mut app = App::new(|s| session::<Mock>(s, &intent, &f));
            assert_eq!(app.settle(32)?, Status::Stable);
            assert!(app.output().unwrap().media.is_some());
            assert_eq!(app.runtime().mounted_len(), count);
            let startup = trace();
            assert_eq!(startup.len(), count);
            before(&startup, Event::Mount(Journal), Event::Mount(Authorization));
            before(&startup, Event::Mount(Peer), Event::Mount(Display));
            before(&startup, Event::Mount(Display), Event::Mount(Authorization));
            before(&startup, Event::Mount(Authorization), Event::Mount(Epoch));
            before(&startup, Event::Mount(Epoch), Event::Mount(Serial));
            before(&startup, Event::Mount(Serial), Event::Mount(Source));
            before(&startup, Event::Mount(Source), Event::Mount(Link));
            before(&startup, Event::Mount(Link), Event::Mount(Sender));
            before(&startup, Event::Mount(Sender), Event::Mount(Audio));
            if mode == Mode::Remote {
                before(&startup, Event::Mount(Link), Event::Mount(Recorder));
                before(&startup, Event::Mount(Recorder), Event::Mount(Sender));
            }
            if production {
                before(&startup, Event::Mount(Recorder), Event::Mount(Production));
                before(&startup, Event::Mount(Production), Event::Mount(Sender));
            }
            app.settle(32)?;
            assert!(trace().is_empty(), "identical desired state must retain everything");
            intent.set(false);
            assert_eq!(app.settle(32)?, Status::Stable);
            assert_eq!(app.runtime().mounted_len(), 1, "only independent peer remains");
            app.shutdown()?;
            assert_eq!(app.runtime().mounted_len(), 0);
            let retirement = trace();
            assert_eq!(retirement.len(), count);
            before(&retirement, Event::Retire(Audio), Event::Retire(Sender));
            before(&retirement, Event::Retire(Sender), Event::Retire(Link));
            before(&retirement, Event::Retire(Link), Event::Retire(Source));
            before(&retirement, Event::Retire(Source), Event::Retire(Authorization));
            before(&retirement, Event::Retire(Authorization), Event::Retire(Journal));
            if mode == Mode::Remote {
                before(&retirement, Event::Retire(Link), Event::Retire(Recorder));
                before(&retirement, Event::Retire(Recorder), Event::Retire(Source));
            }
            if production {
                before(&retirement, Event::Retire(Journal), Event::Retire(Production));
                before(&retirement, Event::Retire(Production), Event::Retire(Peer));
            }
        }
        Ok(())
    }

    #[test]
    fn every_mount_failure_compensates_exactly_the_acquired_hosts() -> HostResult<()> {
        for failed in ALL {
            reset();
            FAIL.with(|x| x.set(Some(failed)));
            let f = facts(Mode::Remote, true);
            let intent = State::new(true);
            let mut app = App::new(|s| session::<Mock>(s, &intent, &f));
            let error = app.settle(32).unwrap_err();
            assert!(error.to_string().contains("injected"), "{failed:?}: {error}");
            let startup = trace();
            assert!(!startup.contains(&Event::Mount(failed)));
            assert_eq!(app.runtime().mounted_len(), startup.len());
            assert_eq!(app.shutdown()?, Status::Stable);
            assert_eq!(app.runtime().mounted_len(), 0);
            let retired = trace();
            assert_eq!(startup.len(), retired.len());
            for event in startup {
                if let Event::Mount(r) = event {
                    assert_eq!(retired.iter().filter(|x| **x == Event::Retire(r)).count(), 1);
                }
            }
        }
        Ok(())
    }

    #[test]
    fn readiness_and_retirement_pause_the_same_graph() -> HostResult<()> {
        reset();
        WAIT_READY.with(|x| x.set(true));
        let f = facts(Mode::Remote, true);
        let intent = State::new(true);
        let mut app = App::new(|s| session::<Mock>(s, &intent, &f));
        assert!(matches!(app.settle(32)?, Status::Pending(_)));
        let events = trace();
        assert!(events.contains(&Event::Mount(Epoch)));
        assert!(!events.contains(&Event::Mount(Source)));
        WAIT_READY.with(|x| x.set(false));
        assert_eq!(app.settle(32)?, Status::Stable);
        assert!(!trace().contains(&Event::Mount(Epoch)));
        WAIT_RETIRE.with(|x| x.set(true));
        intent.set(false);
        assert!(matches!(app.settle(32)?, Status::Pending(_)));
        let events = trace();
        assert!(events.contains(&Event::Retire(Audio)));
        assert!(events.contains(&Event::Pending(Sender)));
        assert!(!events.contains(&Event::Retire(Link)));
        assert!(!events.contains(&Event::Retire(Authorization)));
        WAIT_RETIRE.with(|x| x.set(false));
        assert_eq!(app.settle(32)?, Status::Stable);
        let events = trace();
        before(&events, Event::Retire(Sender), Event::Retire(Link));
        before(&events, Event::Retire(Link), Event::Retire(Authorization));
        app.shutdown()?;
        assert_eq!(app.runtime().mounted_len(), 0);
        Ok(())
    }
    #[test]
    fn every_retirement_failure_preserves_uncertified_hosts_and_retries_once() -> HostResult<()> {
        for failed in ALL {
            reset();
            let f = Facts::new(Budget::for_profile(Profile::Product, 3600).unwrap(),
                Mode::Remote, Some(ProductionBackend::Software), &STOP);
            let intent = State::new(true);
            let mut app = App::new(|s| session::<Mock>(s, &intent, &f));
            app.settle(32)?;
            assert_eq!(trace().len(), ALL.len());
            RETIRE_FAIL.with(|x| x.set(Some(failed)));
            intent.set(false);
            let first = app.settle(32);
            // Peer is intentionally retained until explicit shutdown.
            if failed != Peer { assert!(first.is_err(), "{failed:?}: {first:?}"); }
            assert!(app.shutdown().is_err());
            assert!(app.runtime().mounted_len() > 0);
            let mut retired = trace();
            assert!(!retired.contains(&Event::Retire(failed)));
            if failed == Sender {
                for held in [Link, Source, Epoch, Authorization, Journal] {
                    assert!(!retired.contains(&Event::Retire(held)), "{held:?} retired before sender join");
                }
            }
            RETIRE_FAIL.with(|x| x.set(None));
            app.shutdown()?;
            retired.extend(trace());
            assert_eq!(app.runtime().mounted_len(), 0);
            for role in ALL {
                assert_eq!(retired.iter().filter(|e| **e == Event::Retire(role)).count(), 1,
                    "{failed:?}: {role:?} retired more or less than once");
            }
        }
        Ok(())
    }

}
