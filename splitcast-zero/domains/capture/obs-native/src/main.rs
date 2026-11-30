//! R4 original-buffer lease adapter for OBS. No encoder.
use std::{cell::RefCell, ffi::{CString,c_char}, fs::File, os::{fd::{AsRawFd,FromRawFd,OwnedFd},unix::fs::MetadataExt}, path::PathBuf, process::{Command,exit}, rc::{Rc,Weak}, sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}}, thread, time::Instant, collections::{HashMap,HashSet}};
use wl_proxy::{baseline::Baseline, object::{Object,ObjectCoreApi,ObjectRcUtils,ObjectUtils}, protocols::{ObjectInterface,
    wayland::{wl_display::{WlDisplay,WlDisplayHandler},wl_registry::{WlRegistry,WlRegistryHandler},wl_compositor::{WlCompositor,WlCompositorHandler},wl_surface::{WlSurface,WlSurfaceHandler},wl_buffer::{WlBuffer,WlBufferHandler},wl_callback::WlCallback},
    linux_dmabuf_v1::{zwp_linux_dmabuf_v1::{ZwpLinuxDmabufV1,ZwpLinuxDmabufV1Handler},zwp_linux_buffer_params_v1::{ZwpLinuxBufferParamsV1,ZwpLinuxBufferParamsV1Handler,ZwpLinuxBufferParamsV1Flags}},
    xdg_shell::{xdg_wm_base::{XdgWmBase,XdgWmBaseHandler},xdg_surface::{XdgSurface,XdgSurfaceHandler},xdg_toplevel::{XdgToplevel,XdgToplevelHandler}}
}, simple::{SimpleProxy,SimpleCommandExt}};
const XR24:u32=u32::from_le_bytes(*b"XR24");
const Y_TILED:u64=0x0100000000000002;
unsafe extern "C" {
    fn zc_listen(path:*const c_char)->i32;
    fn zc_offer(listener:i32,fd:i32,stride:u32,offset:u32,modifier:u64,generation:u64,device:u64,inode:u64,commit_ns:u64)->i32;
    fn zc_finish(lease:i32)->i32;
    fn zc_now_ns()->u64;
}
struct Lease { socket:i32, started:Instant, generation:u64, commit_ns:u64 }
#[derive(Default)]
struct Admission { selected:Option<u64>, active:Option<(u64,u64)>, eligible:HashSet<u64>, accepted:u64, cancelled:u64 }
#[derive(Clone)]
struct Shared {
    listener:Arc<OwnedFd>, armed:Arc<PathBuf>, app:Arc<String>, stop:Arc<AtomicBool>,
    seq:Arc<AtomicU64>, state:Arc<Mutex<Admission>>,
    allocations:Arc<Mutex<HashMap<(u64,u64),std::sync::Weak<AtomicBool>>>>,
    seen:Arc<Mutex<HashMap<(u64,u64),bool>>>,
}
impl Shared {
    fn disarm(&self){self.stop.store(true,Ordering::SeqCst);let _=std::fs::remove_file(self.armed.as_path());let _=std::fs::write(self.armed.with_file_name("BLOCKED"),b"restart trial to rearm\n");}
    fn disarm_protocol(&self){
        self.disarm();
        if self.state.lock().unwrap().active.is_some(){eprintln!("FATAL unsupported release protocol while lease active");exit(1)}
    }
    fn track_toplevel(&self,token:u64,eligible:bool){
        let mut a=self.state.lock().unwrap();
        if eligible {a.eligible.insert(token);}else{a.eligible.remove(&token);}
        if a.eligible.len()>1 && a.selected.is_some(){self.disarm();eprintln!("CAPTURE_STOP ambiguous game toplevel");}
    }
    fn event(&self,token:u64,_kind:&'static str,_generation:u64){
        let mut a=self.state.lock().unwrap();
        if self.stop.load(Ordering::SeqCst) || !self.armed.is_file() || a.selected.is_some_and(|x|x!=token){return}
        if a.eligible.len()!=1 || !a.eligible.contains(&token){return}
        if a.selected.is_none(){a.selected=Some(token); eprintln!("SELECTED_SOURCE token={token} app={:?}",self.app);}
    }
    fn source_lost(&self, token:u64){
        if self.state.lock().unwrap().selected==Some(token){self.disarm();eprintln!("CAPTURE_STOP source_lost");}
    }
}
#[derive(Clone)]
struct Plane {fd:Rc<OwnedFd>,stride:u32,offset:u32,modifier:u64}
struct Buffer {shared:Shared,plane:Plane,owner:Option<Weak<RefCell<Role>>>,ambiguous:bool,alias:Arc<AtomicBool>,committed:bool,key:(u64,u64),lease:Option<Lease>,generation:u64,commit_ns:u64}
impl WlBufferHandler for Buffer {
    fn handle_release(&mut self,slf:&Rc<WlBuffer>){
        let began=Instant::now();
        if let Some(role)=self.owner.as_ref().and_then(Weak::upgrade){
            let r=role.borrow();
            if self.committed && r.active && r.toplevel && r.app.as_str()==self.shared.app.as_str() {
                self.shared.event(r.token,"release",self.generation);

            }
        }
        let report=self.finish_lease(began);
        self.committed=false;
        slf.send_release();
        if let Some(report)=report{eprintln!("{report}");}
    }
    fn handle_destroy(&mut self,slf:&Rc<WlBuffer>){
        if self.lease.is_some(){self.shared.disarm();if let Some(report)=self.finish_lease(Instant::now()){eprintln!("{report}");}eprintln!("CAPTURE_STOP leased buffer destroyed");}
        slf.send_destroy();
    }
}
impl Buffer {
    fn try_start(&mut self,token:u64){
        if !self.committed || self.ambiguous || self.alias.load(Ordering::SeqCst) || self.lease.is_some(){return}
        let mut a=self.shared.state.lock().unwrap();
        if self.shared.stop.load(Ordering::SeqCst)||a.active.is_some()||a.selected!=Some(token)||a.eligible.len()!=1||!a.eligible.contains(&token)||!self.shared.armed.is_file(){return}
        let started=Instant::now();
        let socket=unsafe{zc_offer(self.shared.listener.as_raw_fd(),self.plane.fd.as_raw_fd(),self.plane.stride,self.plane.offset,self.plane.modifier,self.generation,self.key.0,self.key.1,self.commit_ns)};
        if socket<0{return}
        a.active=Some(self.key);
        self.lease=Some(Lease{socket,started,generation:self.generation,commit_ns:self.commit_ns});
    }
    fn finish_lease(&mut self,gate_start:Instant)->Option<String>{
        let lease=self.lease.take()?;
        let result=unsafe{zc_finish(lease.socket)};
        if result<0 {eprintln!("FATAL ownership uncertain; Wayland proxy stops WITHOUT forwarding release generation={}",lease.generation);exit(1)}
        let mut a=self.shared.state.lock().unwrap();
        if result==1{a.accepted+=1;}else{a.cancelled+=1;}
        a.active=None;
        Some(format!("ZC_LEASE generation={} dev={} inode={} commit_ns={} result={} release_gate_ms={:.6} lease_ms={:.6}",lease.generation,self.key.0,self.key.1,lease.commit_ns,result,gate_start.elapsed().as_secs_f64()*1000.0,lease.started.elapsed().as_secs_f64()*1000.0))
    }
}

#[derive(Default)]
struct Role { token:u64,toplevel:bool,active:bool,app:String }
struct Surface {shared:Shared,role:Rc<RefCell<Role>>,pending:Option<Option<Rc<WlBuffer>>>,previous:Option<Weak<WlBuffer>>}
impl WlSurfaceHandler for Surface {
    fn handle_attach(&mut self,slf:&Rc<WlSurface>,buffer:Option<&Rc<WlBuffer>>,x:i32,y:i32){
        self.pending=Some(buffer.cloned());slf.send_attach(buffer,x,y);
    }
    fn handle_commit(&mut self,slf:&Rc<WlSurface>){
        if let Some(pending)=self.pending.take(){
            self.role.borrow_mut().active=pending.is_some();
            if let Some(buffer)=pending {
                let supported=buffer.try_get_handler_ref::<Buffer>().is_ok();
                let selected={let r=self.role.borrow();r.active&&r.toplevel&&r.app.as_str()==self.shared.app.as_str()};
                if !supported {self.shared.source_lost(self.role.borrow().token);self.previous=None;}
                if supported && selected {
                    if let Some(prev)=self.previous.as_ref().and_then(Weak::upgrade){
                        if !Rc::ptr_eq(&prev,&buffer){
                            if let Ok(mut b)=prev.try_get_handler_mut::<Buffer>(){
                                if b.owner.as_ref().is_some_and(|o|o.ptr_eq(&Rc::downgrade(&self.role))){b.try_start(self.role.borrow().token);}
                            }
                        }
                    }
                }
                if let Ok(mut b)=buffer.try_get_handler_mut::<Buffer>() {
                    if b.lease.is_some(){eprintln!("FATAL unexpected reattach of leased buffer");exit(1)}
                    if let Some(owner)=&b.owner {if !owner.ptr_eq(&Rc::downgrade(&self.role)){b.ambiguous=true;self.shared.source_lost(self.role.borrow().token);}}
                    else {b.owner=Some(Rc::downgrade(&self.role));}
                    b.committed=true;b.generation=self.shared.seq.fetch_add(1,Ordering::SeqCst);b.commit_ns=unsafe{zc_now_ns()};
                    if selected {self.shared.event(self.role.borrow().token,"commit",b.generation);}
                    self.previous=Some(Rc::downgrade(&buffer));
                }
            } else {self.previous=None;self.shared.source_lost(self.role.borrow().token);}
        }
        slf.send_commit();
    }
    fn handle_destroy(&mut self,slf:&Rc<WlSurface>){self.role.borrow_mut().active=false;self.shared.source_lost(self.role.borrow().token);self.shared.track_toplevel(self.role.borrow().token,false);slf.send_destroy();}
    fn handle_get_release(&mut self,slf:&Rc<WlSurface>,callback:&Rc<WlCallback>){self.shared.disarm_protocol();eprintln!("CAPTURE_STOP additional release protocol");slf.send_get_release(callback);}
}
struct Xdg(Shared,Rc<RefCell<Role>>);
impl XdgSurfaceHandler for Xdg {
    fn handle_get_toplevel(&mut self,slf:&Rc<XdgSurface>,id:&Rc<XdgToplevel>){self.1.borrow_mut().toplevel=true;id.set_handler(Toplevel(self.0.clone(),self.1.clone()));slf.send_get_toplevel(id);}
}
struct Toplevel(Shared,Rc<RefCell<Role>>);
impl XdgToplevelHandler for Toplevel {
    fn handle_set_app_id(&mut self,slf:&Rc<XdgToplevel>,app_id:&str){let mut r=self.1.borrow_mut();if r.app!=app_id && !r.app.is_empty(){self.0.source_lost(r.token);}r.app=app_id.to_owned();self.0.track_toplevel(r.token,r.toplevel&&r.app.as_str()==self.0.app.as_str());eprintln!("OBSERVED_APP_ID {app_id:?}");slf.send_set_app_id(app_id);}
    fn handle_destroy(&mut self,slf:&Rc<XdgToplevel>){let mut r=self.1.borrow_mut();r.toplevel=false;r.active=false;self.0.source_lost(r.token);self.0.track_toplevel(r.token,false);slf.send_destroy();}
}
impl XdgWmBaseHandler for Shared {
    fn handle_get_xdg_surface(&mut self,slf:&Rc<XdgWmBase>,id:&Rc<XdgSurface>,surface:&Rc<WlSurface>){if let Ok(s)=surface.try_get_handler_ref::<Surface>(){id.set_handler(Xdg(self.clone(),s.role.clone()));}slf.send_get_xdg_surface(id,surface);}
}
impl WlDisplayHandler for Shared {
    fn handle_get_registry(&mut self,slf:&Rc<WlDisplay>,registry:&Rc<WlRegistry>){registry.set_handler(self.clone());slf.send_get_registry(registry);}
}
impl WlRegistryHandler for Shared {
    fn handle_bind(&mut self,slf:&Rc<WlRegistry>,name:u32,id:Rc<dyn Object>){
        match id.interface(){
            ObjectInterface::WlCompositor=>id.downcast::<WlCompositor>().set_handler(self.clone()),
            ObjectInterface::ZwpLinuxDmabufV1=>id.downcast::<ZwpLinuxDmabufV1>().set_handler(self.clone()),
            ObjectInterface::XdgWmBase=>id.downcast::<XdgWmBase>().set_handler(self.clone()),
            ObjectInterface::WpLinuxDrmSyncobjManagerV1|ObjectInterface::ZwpLinuxExplicitSynchronizationV1=>{self.disarm_protocol();eprintln!("CAPTURE_STOP explicit sync bound");}
            _=>{}
        }slf.send_bind(name,id);
    }
}
impl WlCompositorHandler for Shared {
    fn handle_create_surface(&mut self,slf:&Rc<WlCompositor>,id:&Rc<WlSurface>){let token=self.seq.fetch_add(1,Ordering::SeqCst);id.set_handler(Surface{shared:self.clone(),role:Rc::new(RefCell::new(Role{token,..Default::default()})),pending:None,previous:None});slf.send_create_surface(id);}
}
impl ZwpLinuxDmabufV1Handler for Shared {
    fn handle_create_params(&mut self,slf:&Rc<ZwpLinuxDmabufV1>,id:&Rc<ZwpLinuxBufferParamsV1>){id.set_handler(Params{shared:self.clone(),plane:None,count:0,unique:true});slf.send_create_params(id);}
}
struct Params {shared:Shared,plane:Option<Plane>,count:u32,unique:bool}
impl ZwpLinuxBufferParamsV1Handler for Params {
    fn handle_add(&mut self,slf:&Rc<ZwpLinuxBufferParamsV1>,fd:&Rc<OwnedFd>,plane_idx:u32,offset:u32,stride:u32,modifier_hi:u32,modifier_lo:u32){
        self.count=self.count.saturating_add(1);
        let modifier=(u64::from(modifier_hi)<<32)|u64::from(modifier_lo);
        // Track identities even when this parameter set cannot be imported by OBS.
        // A second registration may alias a supported buffer with another layout.
        match fd.try_clone().and_then(|fd|File::from(fd).metadata()) {
            Ok(meta)=>{
                let key=(meta.dev(),meta.ino());
                if self.shared.state.lock().unwrap().active==Some(key){eprintln!("FATAL alias registered while leased");exit(1)}
                let mut seen=self.shared.seen.lock().unwrap();
                if seen.len()>=4096{self.shared.disarm();self.unique=false;}
                else if seen.contains_key(&key){
                    seen.insert(key,true);
                    self.unique=false;
                    if let Some(old)=self.shared.allocations.lock().unwrap().get(&key).and_then(std::sync::Weak::upgrade){old.store(true,Ordering::SeqCst);}
                }else{seen.insert(key,false);}
            }
            Err(_)=>{self.shared.disarm_protocol();self.unique=false;}
        }
        if plane_idx==0&&self.count==1&&modifier==Y_TILED&&offset==0&&stride==5504{self.plane=Some(Plane{fd:fd.clone(),stride,offset,modifier});}
        slf.send_add(fd,plane_idx,offset,stride,modifier_hi,modifier_lo);
    }
    fn handle_create_immed(&mut self,slf:&Rc<ZwpLinuxBufferParamsV1>,buffer:&Rc<WlBuffer>,width:i32,height:i32,format:u32,flags:ZwpLinuxBufferParamsV1Flags){
        if self.count==1&&width==1366&&height==768&&format==XR24&&flags.0==0 {
            if let Some(plane)=self.plane.take(){
                let meta=plane.fd.try_clone().and_then(|fd|File::from(fd).metadata());
                if let Ok(meta)=meta {
                    let key=(meta.dev(),meta.ino());
                    if self.shared.state.lock().unwrap().active==Some(key){eprintln!("FATAL alias of leased allocation");exit(1)}
                    let alias_seen=self.shared.seen.lock().unwrap().get(&key).copied().unwrap_or(true);
                    let mut map=self.shared.allocations.lock().unwrap();map.retain(|_,v|v.strong_count()>0);
                    let alias=if let Some(old)=map.get(&key).and_then(std::sync::Weak::upgrade){old.store(true,Ordering::SeqCst);old}else{Arc::new(AtomicBool::new(!self.unique||alias_seen))};
                    map.insert(key,Arc::downgrade(&alias));drop(map);
                    buffer.set_handler(Buffer{shared:self.shared.clone(),plane,owner:None,ambiguous:false,alias,committed:false,key,lease:None,generation:0,commit_ns:0});
                }
            }
        }self.plane=None;slf.send_create_immed(buffer,width,height,format,flags);
    }
}
fn main(){
    let args:Vec<String>=std::env::args().collect();
    if args.len()!=3{eprintln!("usage: zc-obs-proxy private-socket arm-file");exit(2)}
    let path=CString::new(args[1].as_str()).expect("socket path");
    let fd=unsafe{zc_listen(path.as_ptr())};
    if fd<0{eprintln!("BLOCKED: listener: {}",std::io::Error::last_os_error());exit(2)}
    let shared=Shared{listener:Arc::new(unsafe{OwnedFd::from_raw_fd(fd)}),armed:Arc::new(PathBuf::from(&args[2])),app:Arc::new("osu!".into()),stop:Arc::new(AtomicBool::new(false)),seq:Arc::new(AtomicU64::new(1)),state:Arc::new(Mutex::new(Admission::default())),allocations:Arc::new(Mutex::new(HashMap::new())),seen:Arc::new(Mutex::new(HashMap::new()))};
    let proxy=SimpleProxy::new(Baseline::ALL_OF_THEM).expect("proxy setup");
    let mut child=Command::new("osu-lazer").with_wayland_display(proxy.display()).env_remove("WAYLAND_SOCKET").spawn().expect("launch osu-lazer");
    let monitor=shared.clone();thread::spawn(move||{
        let status=child.wait().expect("wait for osu-lazer");monitor.disarm();
        let deadline=Instant::now()+std::time::Duration::from_secs(5);
        loop {if monitor.state.lock().unwrap().active.is_none()||Instant::now()>=deadline{break}thread::sleep(std::time::Duration::from_millis(10));}
        let a=monitor.state.lock().unwrap();
        eprintln!("ZC_EXIT accepted={} cancelled={} active={:?} child={status}",a.accepted,a.cancelled,a.active);
        exit(if status.success()&&a.active.is_none(){0}else{3});
    });
    let err=proxy.run(move||shared.clone());eprintln!("BLOCKED: proxy terminated: {err}");exit(2)
}
