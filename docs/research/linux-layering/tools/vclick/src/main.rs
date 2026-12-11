// Test tool for #120 (not part of Atlas): hold a wlr virtual pointer open, move to (x, y) in an
// output of w x h, click the left button, keep the device a moment.
use std::{thread::sleep, time::Duration};
use wayland_client::{protocol::{wl_registry, wl_seat}, Connection, Dispatch, QueueHandle};
use wayland_protocols_wlr::virtual_pointer::v1::client::{zwlr_virtual_pointer_manager_v1 as mgr, zwlr_virtual_pointer_v1 as vp};
#[derive(Default)] struct S { seat: Option<wl_seat::WlSeat>, m: Option<mgr::ZwlrVirtualPointerManagerV1> }
impl Dispatch<wl_registry::WlRegistry, ()> for S {
    fn event(s: &mut Self, r: &wl_registry::WlRegistry, e: wl_registry::Event, _: &(), _: &Connection, qh: &QueueHandle<Self>) {
        if let wl_registry::Event::Global { name, interface, .. } = e {
            if interface == "wl_seat" { s.seat = Some(r.bind(name, 1, qh, ())); }
            if interface == "zwlr_virtual_pointer_manager_v1" { s.m = Some(r.bind(name, 1, qh, ())); }
        }
    }
}
wayland_client::delegate_noop!(S: ignore wl_seat::WlSeat);
wayland_client::delegate_noop!(S: ignore mgr::ZwlrVirtualPointerManagerV1);
wayland_client::delegate_noop!(S: ignore vp::ZwlrVirtualPointerV1);
fn main() {
    let a: Vec<u32> = std::env::args().skip(1).map(|v| v.parse().unwrap()).collect();
    let (x, y, w, h) = (a[0], a[1], a[2], a[3]);
    let conn = Connection::connect_to_env().unwrap();
    let mut q = conn.new_event_queue();
    let qh = q.handle();
    conn.display().get_registry(&qh, ());
    let mut s = S::default();
    q.roundtrip(&mut s).unwrap();
    let p = s.m.as_ref().expect("no virtual pointer manager").create_virtual_pointer(s.seat.as_ref(), &qh, ());
    q.roundtrip(&mut s).unwrap();
    sleep(Duration::from_millis(800));
    p.motion_absolute(0, x, y, w, h); p.frame(); conn.flush().unwrap();
    sleep(Duration::from_millis(300));
    p.button(10, 0x110, wayland_client::protocol::wl_pointer::ButtonState::Pressed); p.frame(); conn.flush().unwrap();
    sleep(Duration::from_millis(50));
    p.button(60, 0x110, wayland_client::protocol::wl_pointer::ButtonState::Released); p.frame(); conn.flush().unwrap();
    sleep(Duration::from_millis(800));
    p.destroy(); conn.flush().unwrap();
}
