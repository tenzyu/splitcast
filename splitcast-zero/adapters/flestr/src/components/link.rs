use anyhow::{Context, Result, ensure};
use flestr::{
    MediaReceivePolicy, PeerKeys, ReceiverConfig, ReceiverHandle, WireEndOutcome,
    media::{Admission, MediaInput, MediaSink},
    net::{DEFAULT_BUFFER_BYTES, Driver, KeyPair},
};
use splitcast_zero_evidence::{
    HostResult, Report, RunDirectory, host, host_error, lifecycle::Proof,
};
use splitcast_zero_reactive::{
    Access, AffineResource, Error, Health, Ref, Resource, Retirement, Transfer,
};
use splitcast_zero_transport::{
    self as ice,
    components::{Mode, RemotePeer},
};
use std::{
    cell::RefCell,
    net::UdpSocket,
    sync::{Arc, Mutex},
    time::Duration,
};

#[derive(Default, Debug)]
struct Received {
    video: usize,
    joins: usize,
    bytes: usize,
    audio: usize,
    last_pts: Option<u64>,
    nonmonotonic: usize,
}
#[derive(Clone, Default)]
struct Counter(Arc<Mutex<Received>>);
impl MediaSink for Counter {
    fn offer(&self, input: MediaInput) -> Admission {
        let mut r = self.0.lock().unwrap();
        match input {
            MediaInput::Compressed(pic) => {
                if r.last_pts.is_some_and(|p| p >= pic.pts_us()) {
                    r.nonmonotonic += 1;
                }
                r.last_pts = Some(pic.pts_us());
                r.video += 1;
                r.joins += usize::from(pic.as_join().is_some());
                r.bytes += pic.data().len();
            }
            MediaInput::Pcm(_) => r.audio += 1,
        }
        Admission::Accepted
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct LinkSpec {
    pub lifetime: u64,
    pub mode: Mode,
    pub report: Report,
}

pub struct Link {
    pub(super) inner: RefCell<LinkInner>,
    sender: Transfer<(Driver, PeerKeys)>,
}
impl AffineResource for Link {
    type Payload = (Driver, PeerKeys);
    fn transfer(&self) -> &Transfer<Self::Payload> {
        &self.sender
    }
}
pub(super) struct LinkInner {
    remote_receiver: Option<ice::ReceiverProcess>,
    rx: Option<ReceiverHandle>,
    sink: Counter,
}
impl LinkInner {
    fn loopback(sink: Counter) -> HostResult<(Driver, PeerKeys, ReceiverHandle)> {
        let tx = UdpSocket::bind("127.0.0.1:0")?;
        let rx = UdpSocket::bind("127.0.0.1:0")?;
        let (tx_addr, rx_addr) = (tx.local_addr()?, rx.local_addr()?);
        let tx_key = KeyPair::generate().map_err(host_error)?;
        let rx_key = KeyPair::generate().map_err(host_error)?;
        let sender = Driver::from_socket(tx, rx_addr, DEFAULT_BUFFER_BYTES).map_err(host_error)?;
        let receiver =
            Driver::from_socket(rx, tx_addr, DEFAULT_BUFFER_BYTES).map_err(host_error)?;
        let receiver_keys = PeerKeys::new(rx_key.private, tx_key.public);
        let sender_keys = PeerKeys::new(tx_key.private, rx_key.public);
        let rx = ReceiverHandle::spawn(
            receiver,
            receiver_keys,
            ReceiverConfig::default(),
            MediaReceivePolicy::compressed(),
            sink,
            None,
        )
        .map_err(host_error)?;
        Ok((sender, sender_keys, rx))
    }
    pub fn request_abort(&mut self) {
        if let Some(r) = &mut self.remote_receiver {
            r.request_abort();
        }
    }
    pub fn poll(&mut self, report: &Report) -> Result<()> {
        if let Some(receiver) = &mut self.remote_receiver {
            if let Some(status) = receiver.poll_exit()? {
                report.session.borrow_mut().completion.receiver_exit = Proof::Failed;
                anyhow::bail!("receiver exited before source seal: {status}");
            }
        }
        Ok(())
    }
}
impl Resource for Link {
    type Props = LinkSpec;
    type Inputs = (Option<Ref<RemotePeer>>, Ref<RunDirectory>);
    fn mount(p: &LinkSpec, (peer, run): &Self::Inputs, a: &Access<'_>) -> HostResult<Self> {
        let sink = Counter::default();
        let (driver, keys, rx, remote_receiver) = match (p.mode, peer) {
            (Mode::Remote, Some(peer)) => {
                let peer = a.get(peer)?;
                let id = &a.get(run)?.id;
                let (d, k, r) = host(ice::connect(
                    &peer.ssh,
                    peer.config.clone(),
                    id,
                    0,
                    p.lifetime,
                ))?;
                (d, k, None, Some(r))
            }
            (Mode::Loopback, None) => {
                let (sender, sender_keys, rx) = LinkInner::loopback(sink.clone())?;
                (sender, sender_keys, Some(rx), None)
            }
            _ => return Err(Error::new("transport mode and declared peer disagree")),
        };

        Ok(Self {
            inner: RefCell::new(LinkInner {
                remote_receiver,
                rx,
                sink,
            }),
            sender: Transfer::new((driver, keys)),
        })
    }
    fn observe(&self, p: &LinkSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Health> {
        host(self.inner.borrow_mut().poll(&p.report))?;
        Ok(Health::Current)
    }
    fn retire(&mut self, p: &LinkSpec, _: &Self::Inputs, _: &Access<'_>) -> HostResult<Retirement> {
        let inner = self.inner.get_mut();
        if p.report.graceful.get() {
            let result = (|| -> Result<()> {
                if let Some(rx) = &inner.rx {
                    let report = rx
                        .closed()
                        .wait_timeout(Duration::from_secs(8))
                        .context("receiver close timeout")??;
                    let mut s = p.report.session.borrow_mut();
                    s.completion.receiver_exit = Proof::Verified;
                    s.completion.receiver_playout = if report.peer_drain
                        == flestr::DrainOutcome::PlayoutComplete
                        && report.wire_end == WireEndOutcome::Received
                    {
                        Proof::Verified
                    } else {
                        Proof::Failed
                    };
                    println!("MANAGED_CLOSE rx={report:?}");
                    ensure!(
                        report.wire_end == WireEndOutcome::Received,
                        "receiver wire end not accepted"
                    );
                    let r = inner.sink.0.lock().unwrap();
                    println!(
                        "LOOPBACK_RECEIVED received={} joins={} audio_blocks={} bytes={} nonmonotonic={}",
                        r.video, r.joins, r.audio, r.bytes, r.nonmonotonic
                    );
                    ensure!(
                        r.video >= 30 && r.joins >= 1 && r.audio > 0 && r.nonmonotonic == 0,
                        "insufficient or nonmonotonic loopback receiver coverage"
                    );
                } else {
                    let result = inner
                        .remote_receiver
                        .as_mut()
                        .context("missing SSH receiver")?
                        .finish();
                    p.report.session.borrow_mut().completion.receiver_exit = if result.is_ok() {
                        Proof::Verified
                    } else {
                        Proof::Unknown
                    };
                    result?;
                    println!("ICE_RECEIVED unobservable_on_sender=true");
                }
                Ok(())
            })();
            if let Err(e) = result {
                p.report.fail("media", e);
                // A failed remote close does not certify remote retirement.
                if p.mode == Mode::Remote {
                    inner.request_abort();
                } else {
                    p.report.graceful.set(false);
                }
            }
        }
        if !p.report.graceful.get() || !p.report.media_ok() {
            inner.request_abort();
            if let Some(rx) = &inner.rx {
                match rx.abort().wait_timeout(Duration::from_secs(6)) {
                    None => return Err(Error::new("receiver worker join unconfirmed")),
                    Some(Err(e)) => p.report.fail("media", e),
                    Some(Ok(_)) => {}
                }
            }
            if let Some(r) = &mut inner.remote_receiver {
                host(r.abort_and_wait())?;
                if p.report.session.borrow().completion.receiver_exit != Proof::Verified {
                    return Err(Error::new(
                        "remote receiver retirement unconfirmed; local SSH exit is not a remote receipt",
                    ));
                }
            }
        }

        Ok(Retirement::Ready)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use flestr::{
        AudioConfig, AudioMode, FrameRate, SenderConfig, SenderExtent, SenderHandle,
        media::VideoLayout,
    };
    use flestr_media::VideoCodec;
    #[test]
    #[ignore = "requires private UDP loopback; run in loopback profile"]
    fn actual_managed_workers_retire_after_affine_driver_transfer() -> Result<()> {
        let sink = Counter::default();
        let (driver, keys, receiver) = LinkInner::loopback(sink)?;
        let mut transfer = Transfer::new((driver, keys));
        let (driver, keys) = transfer.take()?;
        assert!(transfer.take().is_err());
        let media = flestr::CodedSenderMedia {
            layout: VideoLayout::new(64, 64, FrameRate::new(25, 1)?)?,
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
