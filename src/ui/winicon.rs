//! Gives the window its icon on Wayland. Normally the icon comes from the
//! installed .desktop file; this also works when the program is not installed.

use super::icons;
use std::ffi::c_void;
use std::io::Write;
use std::os::fd::{AsFd, FromRawFd};
use std::ptr::NonNull;
use wayland_backend::client::{Backend, ObjectId};
use wayland_client::globals::{registry_queue_init, GlobalListContents};
use wayland_client::protocol::{wl_buffer::WlBuffer, wl_registry::WlRegistry, wl_shm, wl_shm::WlShm, wl_shm_pool::WlShmPool};
use wayland_client::{delegate_noop, Connection, Dispatch, Proxy, QueueHandle};
use wayland_protocols::xdg::shell::client::xdg_toplevel::XdgToplevel;
use wayland_protocols::xdg::toplevel_icon::v1::client::{
    xdg_toplevel_icon_manager_v1::XdgToplevelIconManagerV1 as Manager, xdg_toplevel_icon_v1::XdgToplevelIconV1 as Icon,
};

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: <WlRegistry as Proxy>::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore WlShm);
delegate_noop!(State: ignore Manager);
delegate_noop!(State: ignore WlBuffer);
delegate_noop!(State: WlShmPool);
delegate_noop!(State: Icon);

const SIZES: [u32; 4] = [32, 48, 64, 128];

/// `display` and `toplevel` must belong to a live window of this thread. Takes
/// effect the next time the window is drawn. None if the desktop cannot do it.
pub unsafe fn set(display: NonNull<c_void>, toplevel: NonNull<c_void>) -> Option<()> {
    let con = Connection::from_backend(unsafe { Backend::from_foreign_display(display.as_ptr().cast()) });
    let id = unsafe { ObjectId::from_ptr(XdgToplevel::interface(), toplevel.as_ptr().cast()) }.ok()?;
    let top = XdgToplevel::from_id(&con, id).ok()?;
    let (globals, mut queue) = registry_queue_init::<State>(&con).ok()?;
    let qh = queue.handle();
    let manager: Manager = globals.bind(&qh, 1..=1, ()).ok()?;
    let shm: WlShm = globals.bind(&qh, 1..=1, ()).ok()?;

    let mut data = Vec::new();
    for px in SIZES {
        // RGBA to the byte order of ARGB numbers; both premultiplied.
        data.extend(icons::svg(icons::LOGO, px)?.chunks_exact(4).flat_map(|c| [c[2], c[1], c[0], c[3]]));
    }
    let fd = unsafe { libc::memfd_create(c"jarvis-icon".as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return None;
    }
    let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
    file.write_all(&data).ok()?;
    let pool = shm.create_pool(file.as_fd(), data.len() as i32, &qh, ());
    let icon = manager.create_icon(&qh, ());
    let mut at = 0;
    let mut buffers = Vec::new();
    for px in SIZES.map(|p| p as i32) {
        let b = pool.create_buffer(at, px, px, px * 4, wl_shm::Format::Argb8888, &qh, ());
        icon.add_buffer(&b, 1);
        buffers.push(b);
        at += px * px * 4;
    }
    manager.set_icon(&top, Some(&icon));
    icon.destroy();
    buffers.iter().for_each(WlBuffer::destroy);
    pool.destroy();
    manager.destroy();
    queue.roundtrip(&mut State).ok()?;
    Some(())
}
