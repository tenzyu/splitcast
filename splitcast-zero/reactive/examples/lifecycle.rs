use splitcast_zero_reactive::*;
use std::net::{SocketAddr, UdpSocket};

struct Endpoint(UdpSocket);
impl Resource for Endpoint {
    type Props = SocketAddr;
    type Inputs = ();
    fn mount(p: &SocketAddr, _: &(), _: &Access<'_>) -> Result<Self> {
        Ok(Self(UdpSocket::bind(p)?))
    }
    fn retire(&mut self, _: &Self::Props, _: &Self::Inputs, _: &Access<'_>) -> Result<Retirement> {
        Ok(Retirement::Ready)
    }
}
struct Network;
impl Component for Network {
    type Props = SocketAddr;
    type Output = Ref<Endpoint>;
    fn render(s: &mut Scope<'_>, p: SocketAddr) -> Result<Self::Output> {
        s.resource::<Endpoint>("udp", p, ())
    }
}

fn main() -> Result<()> {
    let enabled = State::new(true);
    let mut app = App::new(|s| {
        if s.read(&enabled) {
            Ok(Some(s.component::<Network>("network", "127.0.0.1:0".parse().unwrap())?))
        } else {
            Ok(None)
        }
    });
    app.flush()?;
    let reference = app.output().unwrap().as_ref().unwrap().clone();
    let address = app.get(&reference)?.0.local_addr()?;
    println!("mount: {address} {:?}", app.runtime().events());
    app.set(&enabled, true)?;
    assert_eq!(app.get(&reference)?.0.local_addr()?, address);
    println!("same state: {:?}; renders={}", app.runtime().events(), app.render_count());
    app.set(&enabled, false)?;
    assert_eq!(app.runtime().mounted_len(), 0);
    println!("removed: {:?}", app.runtime().events());
    app.set(&enabled, true)?;
    println!("restored: {:?}", app.runtime().events());
    app.shutdown()?;
    Ok(())
}
