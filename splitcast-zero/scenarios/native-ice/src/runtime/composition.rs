//! The desired state of a Splitcast session. No host operations.
use super::*;
use splitcast_zero_reactive::Desired;

mod bindings;
pub(super) use bindings::{Bindings, Native};

pub(super) fn desired<B: Bindings>(f: &Facts) -> impl Desired {
    let (journal, peer) = (B::JOURNAL, B::PEER);
    let (display, authorization, epoch, serial) =
        (B::DISPLAY, B::AUTHORIZATION, B::EPOCH, B::SERIAL);
    let (source, link, sender, audio) = (B::SOURCE, B::LINK, B::SENDER, B::AUDIO);
    let recorder = B::RECORDER.when(f.remote());
    let production = B::PRODUCTION.when(f.production_backend.is_some());

    (
        journal.with(f, ()),
        peer.with(f, ()).start_after(journal).retire_after(journal),

        display.with(f, peer),
        authorization.with(f, (display, journal)),
        epoch.with(f, authorization),
        serial.with(f, (authorization, epoch)),

        source.with(f, (display, epoch, serial)).retire_after(recorder),
        link.with(f, (source, peer, journal)),

        recorder.map(|r| r.with(f, peer).start_after(link).retire_after(link)),
        production.map(|r| r.with(f, peer).start_after(recorder).retire_after(journal)),

        sender.with(f, (source, link.consume(), journal, epoch, recorder, production)),
        audio.with(f, (sender, serial)),
    )
}

#[cfg(test)]
mod tests;
