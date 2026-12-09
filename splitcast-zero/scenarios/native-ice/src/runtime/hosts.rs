//! Physical hosts for the declarative native-ice scenario.
//! Resource retirement certifies safe host destruction, not media success.
//! All domain completion proofs and errors are separately recorded.
use super::*;
use splitcast_zero_reactive::{Access, AffineResource, Consume, Error, Health, Readiness, Ref, Resource, Retirement, State, Transfer};
use splitcast_zero_reactive::Result as HostResult;
use std::{cell::{Cell, RefCell}, path::PathBuf, rc::{Rc, Weak}};
use flestr_platform::IntelVaDisplay;
use crate::audio::AudioCapture;
use super::media::Live;

pub(super) fn host_error(e: impl std::fmt::Display) -> Error {
    Error::new(e.to_string())
}
pub(super) fn host<T>(r: anyhow::Result<T>) -> HostResult<T> { r.map_err(host_error) }

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Progress {
    pub journal_open: bool,
    pub link_open: bool,
    pub recorder_open: bool,
    pub sender_retired: bool,
    pub link_retired: bool,
    pub recorder_retired: bool,
    pub capture_retired: bool,
    pub journal_retired: bool,
}

/// Session evidence is not resource ownership. It is shared observation
/// authority, survives failed render/commit, and contains no native handles
/// except the independently owned SSH endpoint used to collect evidence.
pub(super) struct RunFacts {
    pub budget: Budget,
    pub mode: Mode,
    pub production_backend: Option<ProductionBackend>,
    pub stop: &'static AtomicBool,
    pub progress: State<Progress>,
    pub session: RefCell<Session>,
    pub graceful: Cell<bool>,
    pub failures: RefCell<BTreeMap<&'static str, String>>,
    pub identity: RefCell<Option<(String, PathBuf)>>,
    pub ssh: RefCell<Option<Rc<ice::SshPeer>>>,
    pub authorization: RefCell<Weak<RefCell<Capture>>>,
}
#[derive(Clone)]
pub(super) struct Facts(pub Rc<RunFacts>);
impl PartialEq for Facts { fn eq(&self, other: &Self) -> bool { Rc::ptr_eq(&self.0, &other.0) } }
impl Eq for Facts {}
impl std::ops::Deref for Facts {
    type Target = RunFacts;
    fn deref(&self) -> &RunFacts { &self.0 }
}
impl Facts {
    pub fn new(budget: Budget, mode: Mode, production_backend: Option<ProductionBackend>,
        stop: &'static AtomicBool) -> Self {
        let remote = mode == Mode::Remote;
        Self(Rc::new(RunFacts {
            budget, mode, production_backend, stop,
            progress: State::new(Progress { recorder_retired: !remote, ..Progress::default() }),
            session: RefCell::new(Session::new(remote, production_backend.is_some())),
            graceful: Cell::new(false), failures: RefCell::new(BTreeMap::new()),
            identity: RefCell::new(None), ssh: RefCell::new(None), authorization: RefCell::new(Weak::new()),
        }))
    }
    pub fn mark(&self, f: impl FnOnce(&mut Progress)) {
        let mut p = self.progress.get(); f(&mut p); self.progress.set(p);
    }
    pub fn fail(&self, scope: &'static str, e: impl std::fmt::Display) {
        let message = e.to_string();
        eprintln!("ZC_RESOURCE_FAILURE {scope}: {message}");
        self.failures.borrow_mut().entry(scope).and_modify(|old| {
            old.push_str("; "); old.push_str(&message);
        }).or_insert(message);
    }
    pub fn media_ok(&self) -> bool {
        !self.failures.borrow().contains_key("media")
            && !self.failures.borrow().contains_key("runtime")
    }
    pub fn auth_ok(&self) -> bool { !self.failures.borrow().contains_key("authorization") }
    pub fn identity(&self) -> HostResult<(String, PathBuf)> {
        self.identity.borrow().clone().ok_or_else(|| Error::new("journal identity unavailable"))
    }
    pub fn remote(&self) -> bool { self.mode == Mode::Remote }
}

pub(super) struct JournalHost {
    pub journal: RefCell<Option<Journal>>,
    facts: Facts,
}
impl Resource for JournalHost {
    type Props = Facts;
    type Inputs = ();
    fn mount(p: &Facts, _: &(), _: &Access<'_>) -> HostResult<Self> {
        let journal = host(Journal::open_default(p.budget.journal_records, p.budget.profile))?;
        let (id, dir) = journal.identity();
        println!("ZC_RUN_ID {id} sender_evidence={}", dir.display());
        *p.identity.borrow_mut() = Some((id.to_owned(), dir.to_owned()));
        p.mark(|x| x.journal_open = true);
        Ok(Self { journal: RefCell::new(Some(journal)), facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        if let Some(journal) = self.journal.get_mut().take() {
            let result = journal.finish(self.facts.media_ok() && self.facts.graceful.get(), Duration::from_secs(5));
            if let Err(e) = result { self.facts.fail("journal", e); }
        }
        self.facts.mark(|x| x.journal_retired = true);
        Ok(Retirement::Ready)
    }
}

/// Immutable validated configuration; only the actual Driver is affine.
pub(super) struct Peer {
    pub ssh: Option<Rc<ice::SshPeer>>,
    pub config: Option<ice::IceConfig>,
    pub production: Option<ProductionConfig>,
}
impl Resource for Peer {
    type Props = Facts;
    type Inputs = ();
    fn mount(p: &Facts, _: &(), _: &Access<'_>) -> HostResult<Self> {
        let (ssh, config, production) = if p.remote() {
            let ssh = Rc::new(host(ice::SshPeer::from_env())?);
            *p.ssh.borrow_mut() = Some(ssh.clone());
            let config = host(ice::IceConfig::resolve(&ssh))?;
            host(crate::remote::preflight(&ssh, config.receiver()))?;
            let production = p.production_backend.map(|b| ProductionConfig::resolve(&ssh, b, p.budget.seconds))
                .transpose().map_err(host_error)?;
            (Some(ssh), Some(config), production)
        } else { (None, None, None) };
        Ok(Self { ssh, config, production })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}

pub(super) struct DisplayHost(pub Arc<IntelVaDisplay>);
impl Resource for DisplayHost {
    type Props = Facts;
    type Inputs = Ref<Peer>;
    fn mount(_: &Facts, peer: &Ref<Peer>, a: &Access<'_>) -> HostResult<Self> {
        a.get(peer)?;
        Ok(Self(host(diagnostic_display())?))
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}

pub(super) struct CaptureHost {
    pub capture: Rc<RefCell<Capture>>,
    facts: Facts,
}
impl Resource for CaptureHost {
    type Props = Facts;
    type Inputs = (Ref<DisplayHost>, Ref<JournalHost>);
    fn mount(p: &Facts, (display, journal): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(display)?; a.get(journal)?;
        let (_, dir) = p.identity()?;
        let run = dir.parent().ok_or_else(|| Error::new("run directory missing"))?;
        let capture = Rc::new(RefCell::new(host(Capture::launch(run))?));
        *p.authorization.borrow_mut() = Rc::downgrade(&capture);
        Ok(Self { capture, facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        let result = self.capture.borrow_mut().release();
        self.facts.session.borrow_mut().completion.authorization_released =
            if result.is_ok() { Proof::Verified } else { Proof::Unknown };
        if let Err(e) = result { self.facts.fail("authorization", e); }
        // Drop closes the local authorization pipe even on unconfirmed release.
        self.facts.mark(|x| x.capture_retired = true);
        Ok(Retirement::Ready)
    }
}

pub(super) struct EpochHost {
    epoch: Option<Arc<Epoch>>,
    authorization: Ref<CaptureHost>,
    deadline: Instant,
    facts: Facts,
}
impl EpochHost {
    pub fn epoch(&self) -> HostResult<&Arc<Epoch>> {
        self.epoch.as_ref().ok_or_else(|| Error::new("epoch is not ready"))
    }
}
impl Resource for EpochHost {
    type Props = Facts;
    type Inputs = Ref<CaptureHost>;
    fn mount(p: &Facts, capture: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(capture)?;
        println!("Start the isolated fullscreen replay/menu in osu!; waiting for an eligible source.");
        Ok(Self { epoch: None, authorization: capture.clone(),
            deadline: Instant::now() + Duration::from_secs(90), facts: p.clone() })
    }
    fn ready(&mut self, a: &Access<'_>) -> HostResult<Readiness> {
        if self.epoch.is_some() { return Ok(Readiness::Ready); }
        self.epoch = host(a.get(&self.authorization)?.capture.borrow_mut().observe_ready(self.facts.stop))?;
        if self.epoch.is_some() { return Ok(Readiness::Ready); }
        if Instant::now() >= self.deadline { return Err(Error::new("capture source readiness deadline")); }
        Ok(Readiness::Pending)
    }
    fn observe(&self, _: &Access<'_>) -> HostResult<Health> {
        if self.epoch()?.is_current() { Ok(Health::Current) }
        else { Err(Error::new("source epoch revoked; isolated session is terminal")) }
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}

pub(super) struct AudioSerial(pub u64);
impl Resource for AudioSerial {
    type Props = Facts;
    type Inputs = (Ref<CaptureHost>, Ref<EpochHost>);
    fn mount(p: &Facts, (capture, epoch): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(epoch)?;
        Ok(Self(host(crate::audio::discover(a.get(capture)?.capture.borrow().process_group(), p.stop))?))
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> { Ok(Retirement::Ready) }
}

pub(super) struct SourceHost {
    pub source: RefCell<Option<Source>>,
    pub timing: Option<Arc<av_provider::NativeTimingAudit>>,
    epoch: Arc<Epoch>,
    facts: Facts,
}
impl Resource for SourceHost {
    type Props = Facts;
    type Inputs = (Ref<DisplayHost>, Ref<EpochHost>, Ref<AudioSerial>);
    fn mount(p: &Facts, (display, epoch, serial): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(serial)?;
        let epoch = a.get(epoch)?.epoch()?.clone();
        let mut source = host(Source::new_vaapi(a.get(display)?.0.clone(), epoch.clone()))?;
        let timing = p.budget.profile.detailed().then(|| Arc::new(av_provider::NativeTimingAudit::new(1024)));
        if let Some(timing) = &timing { source.set_native_timing_audit(timing.clone()); }
        Ok(Self { source: RefCell::new(Some(source)), timing, epoch, facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        if self.facts.graceful.get() && !self.epoch.is_current() {
            self.facts.fail("media", "source epoch changed before final retirement");
        }
        if self.source.get_mut().as_ref().is_some_and(|source| !source.pool_released()) {
            self.facts.session.borrow_mut().completion.gpu_pool = Proof::Failed;
            return Err(Error::new("GPU retirement unproven; retain native dependency closure"));
        }
        drop(self.source.get_mut().take());
        Ok(Retirement::Ready)
    }
}

pub(super) struct Link {
    pub inner: RefCell<LinkInner>,
    sender: Transfer<(Driver, PeerKeys)>,
    facts: Facts,
}
impl AffineResource for Link {
    type Payload = (Driver, PeerKeys);
    fn transfer(&self) -> &Transfer<Self::Payload> { &self.sender }
}
pub(super) struct LinkInner {
    pub remote_receiver: Option<ice::ReceiverProcess>,
    pub rx: Option<ReceiverHandle>,
    pub sink: Counter,
}
impl LinkInner {
    fn loopback(sink: Counter) -> HostResult<(Driver, PeerKeys, ReceiverHandle)> {
            let tx=UdpSocket::bind("127.0.0.1:0")?;
            let rx=UdpSocket::bind("127.0.0.1:0")?;
            let (tx_addr,rx_addr)=(tx.local_addr()?,rx.local_addr()?);
            let tx_key=KeyPair::generate().map_err(host_error)?;
            let rx_key=KeyPair::generate().map_err(host_error)?;
            let sender=Driver::from_socket(tx,rx_addr,DEFAULT_BUFFER_BYTES).map_err(host_error)?;
            let receiver=Driver::from_socket(rx,tx_addr,DEFAULT_BUFFER_BYTES).map_err(host_error)?;
            let receiver_keys=PeerKeys::new(rx_key.private,tx_key.public);
            let sender_keys=PeerKeys::new(tx_key.private,rx_key.public);
            let rx=ReceiverHandle::spawn(receiver,receiver_keys,ReceiverConfig::default(),
                MediaReceivePolicy::compressed(),sink,None).map_err(host_error)?;
            Ok((sender,sender_keys,rx))
    }
    pub fn request_abort(&mut self) {
        if let Some(r) = &mut self.remote_receiver { r.request_abort(); }
    }
    pub fn poll(&mut self, facts: &Facts) -> Result<()> {
        if let Some(receiver) = &mut self.remote_receiver {
            if let Some(status) = receiver.poll_exit()? {
                facts.session.borrow_mut().completion.receiver_exit = Proof::Failed;
                anyhow::bail!("receiver exited before source seal: {status}");
            }
        }
        Ok(())
    }
}
impl Resource for Link {
    type Props = Facts;
    type Inputs = (Ref<SourceHost>, Ref<Peer>, Ref<JournalHost>);
    fn mount(p: &Facts, (source, peer, journal): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(source)?; a.get(journal)?;
        let peer = a.get(peer)?;
        let sink = Counter::default();
        let (driver, keys, rx, remote_receiver) = if let Some(ssh) = &peer.ssh {
            let config = peer.config.clone().ok_or_else(|| Error::new("ICE configuration missing"))?;
            let (id, _) = p.identity()?;
            let (d, k, r) = host(ice::connect(ssh, config, &id, 0, p.budget.receiver_lifetime()))?;
            (d, k, None, Some(r))
        } else {
            let (sender, sender_keys, rx) = LinkInner::loopback(sink.clone())?;
            (sender,sender_keys,Some(rx),None)
        };
        p.mark(|x| x.link_open = true);
        Ok(Self { inner: RefCell::new(LinkInner {
            remote_receiver, rx, sink
        }), sender: Transfer::new((driver,keys)), facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        let inner = self.inner.get_mut();
        if self.facts.graceful.get() {
            let result = (|| -> Result<()> {
                if let Some(rx) = &inner.rx {
                    let report = rx.closed().wait_timeout(Duration::from_secs(8))
                        .context("receiver close timeout")??;
                    let mut s = self.facts.session.borrow_mut();
                    s.completion.receiver_exit = Proof::Verified;
                    s.completion.receiver_playout = if report.peer_drain==flestr::DrainOutcome::PlayoutComplete
                        && report.wire_end==WireEndOutcome::Received { Proof::Verified } else { Proof::Failed };
                    println!("MANAGED_CLOSE rx={report:?}");
                    ensure!(report.wire_end==WireEndOutcome::Received, "receiver wire end not accepted");
                    let r = inner.sink.0.lock().unwrap();
                    println!("LOOPBACK_RECEIVED received={} joins={} audio_blocks={} bytes={} nonmonotonic={}",
                        r.video,r.joins,r.audio,r.bytes,r.nonmonotonic);
                    ensure!(r.video>=30 && r.joins>=1 && r.audio>0 && r.nonmonotonic==0,
                        "insufficient or nonmonotonic loopback receiver coverage");
                } else {
                    let result = inner.remote_receiver.as_mut().context("missing SSH receiver")?.finish();
                    self.facts.session.borrow_mut().completion.receiver_exit =
                        if result.is_ok() { Proof::Verified } else { Proof::Unknown };
                    result?;
                    println!("ICE_RECEIVED unobservable_on_sender=true");
                }
                Ok(())
            })();
            if let Err(e) = result {
                self.facts.fail("media", e);
                // Preserve the original recorder flush attempt after a remote
                // receiver failure. The failure still blocks session success.
                if self.facts.remote() { inner.request_abort(); }
                else { self.facts.graceful.set(false); }
            }
        }
        if !self.facts.graceful.get() || !self.facts.media_ok() {
            inner.request_abort();
            if let Some(rx) = &inner.rx {
                match rx.abort().wait_timeout(Duration::from_secs(6)) {
                    None => return Err(Error::new("receiver worker join unconfirmed")),
                    Some(Err(e)) => self.facts.fail("media", e),
                    Some(Ok(_)) => {}
                }
            }
            if let Some(r) = &mut inner.remote_receiver {
                host(r.abort_and_wait())?;
            }
        }
        self.facts.mark(|x| x.link_retired = true);
        Ok(Retirement::Ready)
    }
}

pub(super) struct RecorderHost {
    pub inner: RefCell<Option<Recorder>>,
    facts: Facts,
}
impl Resource for RecorderHost {
    type Props = Facts;
    type Inputs = Ref<Peer>;
    fn mount(p: &Facts, peer: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let ssh = a.get(peer)?.ssh.as_ref().ok_or_else(|| Error::new("recorder requires remote peer"))?;
        let (id, _) = p.identity()?;
        let recorder = host(Recorder::start(ssh, &id, p.budget.seconds, p.budget.recording_bytes))?;
        p.mark(|x| x.recorder_open = true);
        Ok(Self { inner: RefCell::new(Some(recorder)), facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        if self.facts.graceful.get() {
            if let Some(r) = self.inner.get_mut().as_mut() {
                let result = r.finish();
                self.facts.session.borrow_mut().completion.recorder_flush =
                    if result.is_ok() { Proof::Verified } else { Proof::Unknown };
                if let Err(e) = result { self.facts.fail("media", e); }
            }
        }
        self.facts.mark(|x| x.recorder_retired = true);
        Ok(Retirement::Ready)
    }
}

pub(super) struct ProductionHost {
    pub inner: RefCell<Option<Production>>,
    facts: Facts,
}
impl Resource for ProductionHost {
    type Props = Facts;
    type Inputs = Ref<Peer>;
    fn mount(p: &Facts, peer: &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let peer = a.get(peer)?;
        let config = peer.production.clone().ok_or_else(|| Error::new("production configuration missing"))?;
        let ssh = peer.ssh.as_ref().ok_or_else(|| Error::new("production requires remote peer"))?;
        let (id, _) = p.identity()?;
        let child = match Production::start(ssh, config, &id, p.budget.seconds) {
            Ok(child) => Some(child),
            Err(e) => {
                p.session.borrow_mut().completion.production_flush = Proof::Failed;
                p.fail("production", e);
                None
            }
        };
        Ok(Self { inner: RefCell::new(child), facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        // Production survives the source and journal, including capture
        // authorization release; its own decoder/hash has a separate receipt.
        if self.facts.graceful.get() && self.facts.media_ok() && self.facts.auth_ok()
            && self.facts.session.borrow().completion.production_flush != Proof::Failed {
            if let Some(child) = self.inner.get_mut().as_mut() {
                match child.finish() {
                    Ok(()) => self.facts.session.borrow_mut().completion.production_flush = Proof::Verified,
                    Err(e) => {
                        self.facts.session.borrow_mut().completion.production_flush = Proof::Failed;
                        self.facts.fail("production", e);
                    }
                }
            }
        }
        Ok(Retirement::Ready)
    }
}

pub(super) struct SenderHost {
    pub live: RefCell<Live>,
    facts: Facts,
    source: Ref<SourceHost>,
    link: Ref<Link>,
    journal: Ref<JournalHost>,
    epoch: Ref<EpochHost>,
}
impl Resource for SenderHost {
    type Props = Facts;
    type Inputs = (Ref<SourceHost>, Consume<Link>, Ref<JournalHost>, Ref<EpochHost>,
        Option<Ref<RecorderHost>>, Option<Ref<ProductionHost>>);
    fn mount(p: &Facts, (source,link,journal,epoch,recorder,production): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        a.get(journal)?; a.get(epoch)?;
        if let Some(r) = recorder { a.get(r)?; }
        if let Some(r) = production { a.get(r)?; }
        let source_host = a.get(source)?;
        let live = host(Live::start(p, source_host, a.take(link)?))?;
        Ok(Self { live: RefCell::new(live), facts: p.clone(), source: source.clone(),
            link: link.reference().clone(), journal: journal.clone(), epoch: epoch.clone() })
    }
    fn ready(&mut self, _: &Access<'_>) -> HostResult<Readiness> {
        host(self.live.get_mut().ready(&self.facts))
    }
    fn retire(&mut self, a: &Access<'_>) -> HostResult<Retirement> {
        let source = a.get(&self.source)?;
        let link = a.get(&self.link)?;
        let journal = a.get(&self.journal)?;
        let epoch = a.get(&self.epoch)?;
        let mut journal = journal.journal.borrow_mut();
        let journal = journal.as_mut().ok_or_else(|| Error::new("journal retired before sender"))?;
        host(self.live.get_mut().retire(&self.facts, source, &mut link.inner.borrow_mut(), journal, epoch.epoch()?))?;
        self.facts.mark(|x| x.sender_retired = true);
        Ok(Retirement::Ready)
    }
}

pub(super) struct AudioHost {
    pub audio: RefCell<Option<AudioCapture>>,
    facts: Facts,
}
impl Resource for AudioHost {
    type Props = Facts;
    type Inputs = (Ref<SenderHost>, Ref<AudioSerial>);
    fn mount(p: &Facts, (sender, serial): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let live = a.get(sender)?.live.borrow();
        let serial = a.get(serial)?.0;
        let audio = host(AudioCapture::start(serial, &live.handle, live.clock()?.clone()))?;
        Ok(Self { audio: RefCell::new(Some(audio)), facts: p.clone() })
    }
    fn retire(&mut self, _: &Access<'_>) -> HostResult<Retirement> {
        if let Some(audio) = self.audio.get_mut().take() {
            if self.facts.graceful.get() {
                match audio.finish() {
                    Ok(summary) => {
                        let mut s = self.facts.session.borrow_mut();
                        s.audio = Some(summary);
                        s.completion.audio_capture = Proof::Verified;
                    }
                    Err(e) => {
                        self.facts.session.borrow_mut().completion.audio_capture = Proof::Failed;
                        self.facts.fail("media", e);
                        self.facts.graceful.set(false);
                    }
                }
            }
        }
        Ok(Retirement::Ready)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    #[ignore = "requires UDP loopback send permission; sandbox sendto returns EPERM"]
    fn actual_managed_workers_retire_after_affine_driver_transfer() -> Result<()> {
        let sink = Counter::default();
        let (driver, keys, receiver) = LinkInner::loopback(sink)?;
        let transfer = Transfer::new((driver, keys));
        let (driver, keys) = transfer.take()?;
        assert!(transfer.take().is_err());
        let media = flestr::CodedSenderMedia {
            layout: VideoLayout::new(64,64,FrameRate::new(25,1)?)?,
            video: VideoCodec::Av1,
            audio: AudioMode::PacedSilence(AudioConfig::pcm().packet_ms(20)),
            extent: SenderExtent::Live,
        };
        let parts = SenderHandle::spawn_coded(driver, keys, SenderConfig::default(), media)?;
        let handle = parts.handle;
        let started = handle.started().wait_timeout(Duration::from_secs(6));
        let tx = handle.abort().wait_timeout(Duration::from_secs(6));
        let rx = receiver.abort().wait_timeout(Duration::from_secs(6));
        // Abort receipts prove worker retirement, not a normal wire-end drain.
        started.context("loopback worker did not start")??;
        tx.context("sender retirement timeout")??;
        rx.context("receiver retirement timeout")??;
        Ok(())
    }
}
