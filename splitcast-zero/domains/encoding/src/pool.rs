//! Encoder-independent VPP context and bounded native NV12 pool.
use super::vaapi::{Evidence, Nv12, Vpp};
use splitcast_zero_capture_lease::Offered;
use splitcast_zero_reactive::{Access, Error, Ref, Resource, Retirement, Result};
use std::{cell::RefCell, ffi::c_void, io, rc::Rc, sync::{Arc, atomic::{AtomicBool, Ordering}}};

/// # Safety
/// Every clone retains the same initialized VA display. The handle stays
/// valid for VA operations, including native reads and destruction.
pub unsafe trait VaDevice: Clone + Send + Sync + 'static {
    fn handle(&self) -> *mut c_void;
}
pub trait VaDisplayResource: Resource {
    type Device: VaDevice;
    fn owner(&self) -> Self::Device;
}
struct Slot<D: VaDevice> {
    display: D,
    surface: Option<Nv12>,
    uncertain: AtomicBool,
}
impl<D: VaDevice> Slot<D> {
    fn new(display: D) -> io::Result<Self> {
        // SAFETY: VaDevice retains the initialized display.
        let surface = unsafe { Nv12::allocate(display.handle())? };
        Ok(Self { display, surface: Some(surface), uncertain: AtomicBool::new(false) })
    }
    fn surface(&self) -> &Nv12 { self.surface.as_ref().expect("live slot") }
}
impl<D: VaDevice> Drop for Slot<D> {
    fn drop(&mut self) {
        if let Some(surface) = self.surface.take() {
            if self.uncertain.load(Ordering::Acquire) {
                std::mem::forget(surface);
            } else {
                // SAFETY: last owner, originating display, certified reads.
                if let Err(error) = unsafe { surface.destroy(self.display.handle()) } {
                    eprintln!("VA NV12 destruction failed: {error}");
                }
            }
        }
    }
}
/// Read-only lease. The Arc is private so safe clients cannot create Weak
/// references that would race the exclusive reservation.
pub struct ReadSlot<D: VaDevice>(Arc<Slot<D>>);
impl<D: VaDevice> ReadSlot<D> {
    pub fn display(&self) -> &D { &self.0.display }
    pub fn surface(&self) -> &Nv12 { self.0.surface() }
    pub fn uncertain(&self) -> bool { self.0.uncertain.load(Ordering::Acquire) }
    pub fn mark_uncertain(&self) { self.0.uncertain.store(true, Ordering::Release); }
    /// # Safety
    /// The external native owner must never create Weak references to this
    /// allocation. It must retain the Arc until all GPU reads are complete.
    pub unsafe fn into_native_owner(self) -> Arc<dyn Send + Sync> { self.0 }
}
pub struct Pool<D: VaDevice> {
    vpp: Vpp,
    slots: [Arc<Slot<D>>; 2],
}
impl<D: VaDevice> Pool<D> {
    pub fn new(display: D) -> io::Result<Self> {
        let slots = [Arc::new(Slot::new(display.clone())?), Arc::new(Slot::new(display.clone())?)];
        // SAFETY: both slots retain the same display.
        let vpp = unsafe { Vpp::new(display.handle())? };
        Ok(Self { vpp, slots })
    }
    pub fn synchronized_completions(&self) -> u64 { self.vpp.synchronized_completions() }
    pub fn released(&self) -> bool {
        !self.vpp.poisoned() && self.slots.iter().all(|s|
            Arc::strong_count(s) == 1 && !s.uncertain.load(Ordering::Acquire))
    }
    pub fn reserve(&mut self) -> Option<Reservation<'_, D>> {
        let slot = self.slots.iter().find(|s|
            Arc::strong_count(s) == 1 && !s.uncertain.load(Ordering::Acquire))?.clone();
        Some(Reservation { slot, vpp: &mut self.vpp })
    }
}
/// Reservation precedes broker acquisition. Dropping an unused reservation
/// performs no native GPU work.
pub struct Reservation<'a, D: VaDevice> {
    slot: Arc<Slot<D>>,
    vpp: &'a mut Vpp,
}
impl<D: VaDevice> Reservation<'_, D> {
    pub fn convert(self, offer: Offered) -> io::Result<(Evidence, ReadSlot<D>)> {
        // SAFETY: no other reader; mutable pool borrow excludes writers.
        // VPP owns the complete R/S transaction and poisons on uncertainty.
        match unsafe { self.vpp.convert(offer, self.slot.surface()) } {
            Ok(evidence) => Ok((evidence, ReadSlot(self.slot))),
            Err(error) => {
                if self.vpp.poisoned() { self.slot.uncertain.store(true, Ordering::Release); }
                Err(error)
            }
        }
    }
}
/// Independent graph owner of VPP and pool; no encoder or scheduler.
pub struct PoolResource<D: VaDisplayResource> {
    pool: Rc<RefCell<Pool<D::Device>>>,
}
impl<D: VaDisplayResource> PoolResource<D> {
    pub fn borrow_owner(&self) -> Rc<RefCell<Pool<D::Device>>> { self.pool.clone() }
}
impl<D: VaDisplayResource> Resource for PoolResource<D> {
    type Props = ();
    type Inputs = Ref<D>;
    fn mount(_: &(), input: &Self::Inputs, access: &Access<'_>) -> Result<Self> {
        let pool = Pool::new(access.get(input)?.owner())?;
        Ok(Self { pool: Rc::new(RefCell::new(pool)) })
    }
    fn retire(&mut self, _: &(), _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        if Rc::strong_count(&self.pool) != 1
            || !self.pool.try_borrow().map_err(|_| Error::new("GPU pool still borrowed"))?.released() {
            return Err(Error::new("GPU pool retirement unproven"));
        }
        Ok(Retirement::Ready)
    }
}
