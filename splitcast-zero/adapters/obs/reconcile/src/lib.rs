//! C ABI at the OBS graphics boundary. No OBS/GL calls occur in Rust.
use splitcast_zero_reactive::{Replacement, Retained};
use std::ffi::c_void;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Frame {
    session: u64, generation: u64, device: u64, inode: u64,
    commit_ns: u64, admission_ns: u64, modifier: u64,
    width: u32, height: u32, stride: u32, offset: u32, format: u32, version: u32,
}
#[repr(C)]
pub struct Value {
    frame: Frame,
    texture: *mut c_void,
    pin: i32,
}
pub struct Slot(Retained<Value>);
type Retire = extern "C" fn(*mut c_void, i32) -> bool;

#[unsafe(no_mangle)]
pub extern "C" fn zc_retained_new() -> *mut Slot {
    Box::into_raw(Box::new(Slot(Retained::default())))
}
/// # Safety
/// live slot, serialized graphics owner, pointer used only until next commit.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_retained_current(slot: *const Slot) -> *const Value {
    // SAFETY: the C owner serializes all accesses and owns this allocation.
    unsafe { slot.as_ref() }.and_then(|s| s.0.current()).map_or(std::ptr::null(), |v| v)
}
/// # Safety
/// live exclusive slot; candidate points to initialized ABI-compatible data.
/// Callback consumes pin on all results, must not reenter this slot.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_retained_commit(slot: *mut Slot, candidate: *const Value,
    ctx: *mut c_void, retire: Retire) -> bool {
    // SAFETY: C owns exclusive slot access under its graphics context lock.
    let Some(slot) = (unsafe { slot.as_mut() }) else { return false };
    // SAFETY: candidate is either null (absence) or a live stack value.
    let desired = match unsafe { candidate.as_ref() } {
        Some(v) => Replacement::Prepared(Value { frame: v.frame, texture: v.texture, pin: v.pin }),
        None => Replacement::Absent,
    };
    slot.0.reconcile(desired, |v| if retire(ctx, v.pin) { Ok(()) } else { Err(()) }).is_ok()
}
/// # Safety
/// slot came from zc_retained_new, no aliases, and has been cleared.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zc_retained_free(slot: *mut Slot) {
    // SAFETY: C transfers ownership exactly once, after graphics cleanup.
    if !slot.is_null() { drop(unsafe { Box::from_raw(slot) }); }
}
