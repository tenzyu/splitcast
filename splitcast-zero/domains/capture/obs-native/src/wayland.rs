//! Wayland protocol adapter. It establishes eligibility and retires ownership
//! before forwarding release; it does not select consumer deadlines or import textures.
use std::{cell::RefCell, fs::File, os::{fd::OwnedFd, unix::fs::MetadataExt}, rc::{Rc, Weak}};
use crate::authority::{Allocation, Shared, APP, Key};
use wl_proxy::{object::{Object,ObjectCoreApi,ObjectRcUtils,ObjectUtils}, protocols::{ObjectInterface,
    wayland::{wl_display::{WlDisplay,WlDisplayHandler},wl_registry::{WlRegistry,WlRegistryHandler},wl_compositor::{WlCompositor,WlCompositorHandler},wl_surface::{WlSurface,WlSurfaceHandler},wl_buffer::{WlBuffer,WlBufferHandler},wl_callback::WlCallback},
    linux_dmabuf_v1::{zwp_linux_dmabuf_v1::{ZwpLinuxDmabufV1,ZwpLinuxDmabufV1Handler},zwp_linux_buffer_params_v1::{ZwpLinuxBufferParamsV1,ZwpLinuxBufferParamsV1Handler,ZwpLinuxBufferParamsV1Flags}},
    xdg_shell::{xdg_wm_base::{XdgWmBase,XdgWmBaseHandler},xdg_surface::{XdgSurface,XdgSurfaceHandler},xdg_toplevel::{XdgToplevel,XdgToplevelHandler}}
}};
const XR24: u32 = u32::from_le_bytes(*b"XR24");
const Y_TILED: u64 = 0x0100000000000002;

struct Buffer {
    allocation: Option<Allocation>,
    owner: Option<Weak<RefCell<Role>>>,
}
impl WlBufferHandler for Buffer {
    fn handle_release(&mut self, slf: &Rc<WlBuffer>) {
        if let Some(a) = &self.allocation {
            if a.retire() { crate::deferred::push(slf.clone(), a.slot()); return; }
        }
        slf.send_release();
    }
    fn handle_destroy(&mut self, slf: &Rc<WlBuffer>) {
        crate::deferred::cancel(slf);
        if let Some(a) = self.allocation.take() { a.destroy(); }
        slf.send_destroy();
    }
}
#[derive(Default)]
struct Fullscreen {
    pending: bool,
    configured: Option<(u32, bool)>,
    acknowledged: Option<bool>,
    committed: bool,
}
impl Fullscreen {
    fn toplevel(&mut self, states: &[u8]) {
        self.pending = states.len() % 4 == 0 &&
            states.chunks_exact(4).any(|x| u32::from_ne_bytes(x.try_into().unwrap()) == 2);
    }
    fn configure(&mut self, serial: u32) { self.configured = Some((serial, self.pending)); }
    fn ack(&mut self, serial: u32) {
        // An older/untracked configure is not sufficient authorization.
        self.acknowledged = Some(self.configured.is_some_and(|(s, f)| s == serial && f));
    }
    fn commit(&mut self) {
        if let Some(f) = self.acknowledged.take() { self.committed = f; }
    }
}
#[derive(Default)]
struct Role { token: u64, toplevel: bool, active: bool, app: String, fullscreen: Fullscreen }
struct Surface {
    shared: Shared,
    role: Rc<RefCell<Role>>,
    token: u64,
    pending: Option<Option<Rc<WlBuffer>>>,
}
impl Surface {
    fn lose(&self) {
        self.shared.source_lost(self.token);
        self.shared.track_toplevel(self.token, false);
    }
}
impl Drop for Surface { fn drop(&mut self) { self.lose(); } }
impl WlSurfaceHandler for Surface {
    fn handle_attach(&mut self, slf: &Rc<WlSurface>, buffer: Option<&Rc<WlBuffer>>, x: i32, y: i32) {
        self.pending = Some(buffer.cloned());
        slf.send_attach(buffer, x, y);
    }
    fn handle_commit(&mut self, slf: &Rc<WlSurface>) {
        {
            let mut r = self.role.borrow_mut();
            let was = r.fullscreen.committed;
            r.fullscreen.commit();
            if self.shared.auto_arm() && was && !r.fullscreen.committed {
                self.shared.source_lost(r.token);
            }
        }
        if let Some(pending) = self.pending.take() {
            self.role.borrow_mut().active = pending.is_some();
            let (token, selected) = {
                let r = self.role.borrow();
                (r.token, r.active && r.toplevel && r.app == APP &&
                    (!self.shared.auto_arm() || r.fullscreen.committed))
            };
            if let Some(buffer) = pending {
                if let Ok(mut b) = buffer.try_get_handler_mut::<Buffer>() {
                    let owner = Rc::downgrade(&self.role);
                    if let Some(previous) = &b.owner {
                        if !previous.ptr_eq(&owner) {
                            if let Some(a) = &b.allocation { a.invalidate(); }
                            if let Some(r) = previous.upgrade() { self.shared.source_lost(r.borrow().token); }
                            self.shared.source_lost(token);
                            crate::deferred::cancel(&buffer);
                            drop(b.allocation.take());
                        }
                    } else { b.owner = Some(owner); }
                    if selected {
                        if let Some(a) = &b.allocation { self.shared.publish(token, a); }
                        else { self.shared.source_lost(token); }
                    }
                } else if selected { self.shared.source_lost(token); }
            } else { self.shared.source_lost(token); }
        }
        slf.send_commit();
    }
    fn handle_destroy(&mut self, slf: &Rc<WlSurface>) {
        self.role.borrow_mut().active = false;
        self.lose();
        slf.send_destroy();
    }
    fn handle_get_release(&mut self, slf: &Rc<WlSurface>, callback: &Rc<WlCallback>) {
        self.shared.disarm_protocol();
        eprintln!("CAPTURE_STOP additional release protocol");
        slf.send_get_release(callback);
    }
}
struct Xdg(Shared, Rc<RefCell<Role>>);
impl XdgSurfaceHandler for Xdg {
    fn handle_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        self.1.borrow_mut().fullscreen.configure(serial);
        slf.send_configure(serial);
    }
    fn handle_ack_configure(&mut self, slf: &Rc<XdgSurface>, serial: u32) {
        self.1.borrow_mut().fullscreen.ack(serial);
        slf.send_ack_configure(serial);
    }
    fn handle_get_toplevel(&mut self, slf: &Rc<XdgSurface>, id: &Rc<XdgToplevel>) {
        self.1.borrow_mut().toplevel = true;
        id.set_handler(Toplevel(self.0.clone(), self.1.clone()));
        slf.send_get_toplevel(id);
    }
}
struct Toplevel(Shared, Rc<RefCell<Role>>);
impl XdgToplevelHandler for Toplevel {
    fn handle_configure(&mut self, slf: &Rc<XdgToplevel>, width: i32, height: i32, states: &[u8]) {
        self.1.borrow_mut().fullscreen.toplevel(states);
        slf.send_configure(width, height, states);
    }
    fn handle_set_app_id(&mut self, slf: &Rc<XdgToplevel>, app_id: &str) {
        let mut role = self.1.borrow_mut();
        if role.app != app_id && !role.app.is_empty() {
            self.0.source_lost(role.token);
        }
        role.app = app_id.to_owned();
        self.0.track_toplevel(role.token, role.toplevel && role.app == APP);
        eprintln!("OBSERVED_APP_ID {app_id:?}");
        slf.send_set_app_id(app_id);
    }
    fn handle_destroy(&mut self, slf: &Rc<XdgToplevel>) {
        let mut role = self.1.borrow_mut();
        role.toplevel = false;
        role.active = false;
        self.0.source_lost(role.token);
        self.0.track_toplevel(role.token, false);
        slf.send_destroy();
    }
}
impl XdgWmBaseHandler for Shared {
    fn handle_get_xdg_surface(&mut self, slf: &Rc<XdgWmBase>, id: &Rc<XdgSurface>, surface: &Rc<WlSurface>) {
        if let Ok(s) = surface.try_get_handler_ref::<Surface>() {
            id.set_handler(Xdg(self.clone(), s.role.clone()));
        }
        slf.send_get_xdg_surface(id, surface);
    }
}
impl WlDisplayHandler for Shared {
    fn handle_get_registry(&mut self, slf: &Rc<WlDisplay>, registry: &Rc<WlRegistry>) {
        registry.set_handler(self.clone());
        slf.send_get_registry(registry);
    }
}
impl WlRegistryHandler for Shared {
    fn handle_bind(&mut self, slf: &Rc<WlRegistry>, name: u32, id: Rc<dyn Object>) {
        match id.interface() {
            ObjectInterface::WlCompositor => id.downcast::<WlCompositor>().set_handler(self.clone()),
            ObjectInterface::ZwpLinuxDmabufV1 => id.downcast::<ZwpLinuxDmabufV1>().set_handler(self.clone()),
            ObjectInterface::XdgWmBase => id.downcast::<XdgWmBase>().set_handler(self.clone()),
            ObjectInterface::WpLinuxDrmSyncobjManagerV1 | ObjectInterface::ZwpLinuxExplicitSynchronizationV1 => {
                self.disarm_protocol();
                eprintln!("CAPTURE_STOP explicit sync bound");
            }
            _ => {}
        }
        slf.send_bind(name, id);
    }
}
impl WlCompositorHandler for Shared {
    fn handle_create_surface(&mut self, slf: &Rc<WlCompositor>, id: &Rc<WlSurface>) {
        let token = self.next();
        id.set_handler(Surface {
            shared: self.clone(),
            role: Rc::new(RefCell::new(Role { token, ..Default::default() })),
            token,
            pending: None,
        });
        slf.send_create_surface(id);
    }
}
impl ZwpLinuxDmabufV1Handler for Shared {
    fn handle_create_params(&mut self, slf: &Rc<ZwpLinuxDmabufV1>, id: &Rc<ZwpLinuxBufferParamsV1>) {
        id.set_handler(Params { shared: self.clone(), plane: None, count: 0, unique: true });
        slf.send_create_params(id);
    }
}

struct Plane { fd: Rc<OwnedFd>, key: Key, stride: u32, offset: u32, modifier: u64 }
struct Params { shared: Shared, plane: Option<Plane>, count: u32, unique: bool }
impl ZwpLinuxBufferParamsV1Handler for Params {
    fn handle_add(&mut self, slf: &Rc<ZwpLinuxBufferParamsV1>, fd: &Rc<OwnedFd>, plane_idx: u32,
                  offset: u32, stride: u32, modifier_hi: u32, modifier_lo: u32) {
        self.count = self.count.saturating_add(1);
        let modifier = (u64::from(modifier_hi) << 32) | u64::from(modifier_lo);
        match fd.try_clone().and_then(|fd| File::from(fd).metadata()) {
            Ok(meta) => {
                let key = (meta.dev(), meta.ino());
                self.unique &= self.shared.note_plane(key);
                if plane_idx == 0 && self.count == 1 && modifier == Y_TILED && offset == 0 && stride == 5504 {
                    self.plane = Some(Plane { fd: fd.clone(), key, stride, offset, modifier });
                }
            }
            Err(_) => { self.shared.disarm_protocol(); self.unique = false; }
        }
        slf.send_add(fd, plane_idx, offset, stride, modifier_hi, modifier_lo);
    }
    fn handle_create_immed(&mut self, slf: &Rc<ZwpLinuxBufferParamsV1>, buffer: &Rc<WlBuffer>,
                           width: i32, height: i32, format: u32, flags: ZwpLinuxBufferParamsV1Flags) {
        if self.unique && self.count == 1 && width == 1366 && height == 768 && format == XR24 && flags.0 == 0 {
            if let Some(p) = self.plane.take() {
                let allocation = self.shared.register(&p.fd, p.key, p.stride, p.offset, p.modifier);
                buffer.set_handler(Buffer { allocation, owner: None });
            }
        }
        self.plane = None;
        slf.send_create_immed(buffer, width, height, format, flags);
    }
}

#[cfg(test)]
mod tests {
    use super::Fullscreen;
    #[test]
    fn fullscreen_requires_matching_ack_and_commit() {
        let mut f = Fullscreen::default();
        f.toplevel(&2u32.to_ne_bytes());
        f.configure(10);
        f.commit();
        assert!(!f.committed);
        f.ack(9);
        f.commit();
        assert!(!f.committed);
        f.ack(10);
        assert!(!f.committed);
        f.commit();
        assert!(f.committed);
        f.toplevel(&1u32.to_ne_bytes());
        f.configure(11);
        f.ack(11);
        assert!(f.committed);
        f.commit();
        assert!(!f.committed);
    }
}
