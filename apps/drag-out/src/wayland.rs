// SPDX-FileCopyrightText: MailCraft contributors
// SPDX-License-Identifier: MIT OR Apache-2.0
//! Dragging files out of the window on Wayland: the compositor's own drag, with an icon.
//!
//! winit speaks no data-device protocol, so this crate keeps a second event queue on the window's
//! own `wl_display` (the technique `smithay-clipboard` uses for the clipboard) and owns the data
//! device of the seat: a press on the window is remembered for the serial a drag needs, and a
//! drag from the list is handed over as a `text/uri-list`.
//!
//! The compositor draws the drag: the origin surface is the window's own, and the icon
//! [`Drag::start_drag`] gives it is a small picture of its own beside the pointer, so the owner
//! sees the file being carried over another program. Without an icon surface Wayland draws
//! nothing at all once the pointer leaves the window, which reads as a drag that never started.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use sctk::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use sctk::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
use sctk::data_device_manager::data_source::{DataSourceHandler, DragSource};
use sctk::data_device_manager::{DataDeviceManagerState, WritePipe};
use sctk::reexports::calloop::EventLoop;
use sctk::reexports::calloop::channel::{self, Channel, Sender};
use sctk::reexports::calloop_wayland_source::WaylandSource;
use sctk::reexports::client::globals::{GlobalList, registry_queue_init};
use sctk::reexports::client::protocol::wl_buffer::{Event as BufferEvent, WlBuffer};
use sctk::reexports::client::protocol::wl_compositor::{Event as CompositorEvent, WlCompositor};
use sctk::reexports::client::protocol::wl_data_device::WlDataDevice;
use sctk::reexports::client::protocol::wl_data_device_manager::DndAction;
use sctk::reexports::client::protocol::wl_data_source::WlDataSource;
use sctk::reexports::client::protocol::wl_pointer::WlPointer;
use sctk::reexports::client::protocol::wl_seat::WlSeat;
use sctk::reexports::client::protocol::wl_shm;
use sctk::reexports::client::protocol::wl_surface::{Event as SurfaceEvent, WlSurface};
use sctk::reexports::client::{Connection, Dispatch, Proxy, QueueHandle};
use sctk::registry::{ProvidesRegistryState, RegistryState};
use sctk::seat::pointer::{PointerEvent, PointerEventKind, PointerHandler};
use sctk::seat::{Capability, SeatHandler, SeatState};
use sctk::shm::raw::RawPool;
use sctk::shm::{Shm, ShmHandler};
use sctk::{delegate_data_device, delegate_pointer, delegate_registry, delegate_seat, delegate_shm, registry_handlers};
use wayland_backend::client::{Backend, ObjectId};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle, RawDisplayHandle, RawWindowHandle};

/// The one MIME type a file drag offers: the files, one `file://` address a line.
const MIME: &str = "text/uri-list";

/// The picture the compositor draws beside the pointer, in pixels each way.
pub(crate) const ICON: i32 = 32;

/// What the worker thread is asked to do.
enum Command {
    /// Hand a `text/uri-list` to the compositor as the drag the owner is making.
    Start(Vec<u8>),
    /// Stop watching the window (the program is quitting).
    Exit,
}

/// A window's connection to the Wayland drag protocol. Dropping it ends the drag and joins the
/// thread that serves it.
pub struct Drag {
    commands: Sender<Command>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drag {
    /// Attach to a live window. `None` when it is not a Wayland window.
    ///
    /// The window must outlive the returned value. The drags it starts run on a thread of their
    /// own, so nothing here waits for the owner to drop the file.
    pub fn attach(window: &(impl HasWindowHandle + HasDisplayHandle)) -> Option<Self> {
        let display = match window.display_handle().ok()?.as_raw() {
            RawDisplayHandle::Wayland(handle) => handle.display,
            _ => return None,
        };
        let raw = match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Wayland(handle) => handle.surface,
            _ => return None,
        };
        // Safety: both pointers come from a live window that the caller keeps alive for as long
        // as this value, which ends the thread that uses them.
        let connection = unsafe { Connection::from_backend(Backend::from_foreign_display(display.as_ptr().cast())) };
        let id = unsafe { ObjectId::from_ptr(WlSurface::interface(), raw.as_ptr().cast()) }.ok()?;
        let surface = WlSurface::from_id(&connection, id).ok()?;
        let (commands, receiver) = channel::channel();
        let thread = std::thread::Builder::new().name("mailcraft-dnd".into()).spawn(move || run(connection, surface, receiver)).ok()?;
        Some(Self { commands, thread: Some(thread) })
    }

    /// Hand `paths` to the compositor as the drag the owner is making now. The owner's button is
    /// still held (the window only lets go of a message once the pointer has left it), which is
    /// what the compositor asks for; a drag with nothing to carry is ignored.
    pub fn start_drag(&self, paths: &[PathBuf]) {
        let paths: Vec<&Path> = paths.iter().map(PathBuf::as_path).filter(|path| !path.as_os_str().is_empty()).collect();
        if paths.is_empty() {
            return;
        }
        let _ = self.commands.send(Command::Start(super::uri_list(&paths).into_bytes()));
    }
}

impl Drop for Drag {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Exit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// A seat of the compositor: what takes the press that starts a drag, and the data device that
/// carries it.
#[derive(Default)]
struct Seat {
    pointer: Option<WlPointer>,
    device: Option<DataDevice>,
    /// The serial of the latest press on our window: a drag is refused without it.
    serial: u32,
}

/// The drag under way: its source, what it offers, and the icon the compositor draws.
/// The drag under way. Its source and icon are kept until the compositor ends the drag: both
/// take themselves away when dropped, which is what ends it.
struct Active {
    #[allow(dead_code)]
    source: DragSource,
    uri_list: Vec<u8>,
    #[allow(dead_code)]
    icon: Icon,
}

/// The picture the compositor follows the pointer with. The surface, its buffer and the pool
/// behind it are kept until the compositor says the drag is over.
struct Icon {
    surface: WlSurface,
    buffer: WlBuffer,
    pool: RawPool,
}

impl Drop for Icon {
    fn drop(&mut self) {
        self.surface.destroy();
        self.buffer.destroy();
        self.pool.pool().destroy();
    }
}

struct State {
    registry: RegistryState,
    seat_state: SeatState,
    manager: DataDeviceManagerState,
    compositor: WlCompositor,
    shm: Shm,
    queue: QueueHandle<Self>,
    seats: HashMap<ObjectId, Seat>,
    /// The seat whose press the next drag starts from.
    latest: Option<ObjectId>,
    surface: WlSurface,
    drag: Option<Active>,
    exit: bool,
}

impl State {
    fn command(&mut self, command: Command) {
        match command {
            Command::Exit => self.exit = true,
            Command::Start(uri_list) => self.start(uri_list),
        }
    }

    /// Hand `uri_list` to the compositor as the owner's drag, with the icon it draws beside the
    /// pointer.
    fn start(&mut self, uri_list: Vec<u8>) {
        // One drag at a time: an earlier one is over, or the compositor would be given two.
        self.drag = None;
        let Some(seat) = self.latest.as_ref().and_then(|id| self.seats.get(id)) else { return };
        let Some(device) = seat.device.as_ref() else { return };
        let Some(icon) = Icon::new(&self.compositor, &self.shm, &self.queue) else { return };
        let source = self.manager.create_drag_and_drop_source(&self.queue, [MIME], DndAction::Copy | DndAction::Move);
        source.start_drag(device, &self.surface, Some(&icon.surface), seat.serial);
        self.drag = Some(Active { source, uri_list, icon });
    }
}

impl Icon {
    /// A small envelope on the program's blue, as the compositor wants it: an ARGB buffer in a
    /// pool of its own, attached to a surface of its own and committed, once.
    fn new(compositor: &WlCompositor, shm: &Shm, queue: &QueueHandle<State>) -> Option<Icon> {
        let stride = ICON * 4;
        let mut pool = RawPool::new((stride * ICON) as usize, shm).ok()?;
        pool.mmap().copy_from_slice(&pixels());
        let buffer = pool.create_buffer(0, ICON, ICON, stride, wl_shm::Format::Argb8888, (), queue);
        let surface = compositor.create_surface(queue, ());
        surface.attach(Some(&buffer), 0, 0);
        surface.damage(0, 0, ICON, ICON);
        surface.commit();
        Some(Icon { surface, buffer, pool })
    }
}

/// The icon's pixels: premultiplied ARGB, which is how `wl_shm` takes them, in the order the
/// bytes go in memory on a little-endian machine (blue, green, red, alpha).
pub(crate) fn pixels() -> [u8; (ICON * ICON * 4) as usize] {
    // The program's blue, and the paper of the envelope on it.
    const BLUE: [u8; 3] = [31, 111, 235];
    const PAPER: [u8; 3] = [255, 255, 255];
    let mut out = [0u8; (ICON * ICON * 4) as usize];
    for y in 0..ICON {
        for x in 0..ICON {
            let (rgb, alpha) = if !rounded(x, y) {
                ([0, 0, 0], 0)
            } else if envelope(x, y) {
                // The envelope's paper, with the flap cut out of it in the blue.
                if flap(x, y) { (BLUE, 255) } else { (PAPER, 255) }
            } else {
                (BLUE, 255)
            };
            let at = ((y * ICON + x) * 4) as usize;
            out[at] = rgb[2];
            out[at + 1] = rgb[1];
            out[at + 2] = rgb[0];
            out[at + 3] = alpha;
        }
    }
    out
}

/// Whether (x, y) is inside the rounded square the icon is drawn on.
fn rounded(x: i32, y: i32) -> bool {
    const RADIUS: i32 = 7;
    let (cx, cy) = (x.clamp(RADIUS, ICON - 1 - RADIUS), y.clamp(RADIUS, ICON - 1 - RADIUS));
    let (dx, dy) = (x - cx, y - cy);
    dx * dx + dy * dy <= RADIUS * RADIUS
}

/// Whether (x, y) is the envelope's paper: a rectangle from (7, 10) to (25, 23).
fn envelope(x: i32, y: i32) -> bool {
    (7..25).contains(&x) && (10..23).contains(&y)
}

/// Whether (x, y) is on the envelope's flap: the two lines from its top corners to its middle,
/// a little over a pixel thick.
fn flap(x: i32, y: i32) -> bool {
    near(x as f32, y as f32, 7.0, 10.0, 16.0, 17.0) || near(x as f32, y as f32, 25.0, 10.0, 16.0, 17.0)
}

/// Whether (px, py) is within a little over a pixel of the line from (ax, ay) to (bx, by).
fn near(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> bool {
    let (dx, dy) = (bx - ax, by - ay);
    let len = dx * dx + dy * dy;
    let along = if len == 0.0 { 0.0 } else { (((px - ax) * dx + (py - ay) * dy) / len).clamp(0.0, 1.0) };
    let (qx, qy) = (ax + dx * along, ay + dy * along);
    (px - qx) * (px - qx) + (py - qy) * (py - qy) <= 1.6
}

/// The worker thread: its own event queue on the window's connection, and the loop that serves
/// it until the program quits.
fn run(connection: Connection, surface: WlSurface, commands: Channel<Command>) {
    let Ok((globals, queue)) = registry_queue_init::<State>(&connection) else { return };
    let Ok(mut event_loop) = EventLoop::<State>::try_new() else { return };
    let queue_handle = queue.handle();
    let Ok(manager) = DataDeviceManagerState::bind(&globals, &queue_handle) else { return };
    let Ok(compositor) = bind_compositor(&globals, &queue_handle) else { return };
    let Ok(shm) = Shm::bind(&globals, &queue_handle) else { return };
    let mut state = State {
        registry: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &queue_handle),
        manager,
        compositor,
        shm,
        queue: queue_handle,
        seats: HashMap::new(),
        latest: None,
        surface,
        drag: None,
        exit: false,
    };
    let handle = event_loop.handle();
    if handle
        .insert_source(commands, |event, _, state| {
            if let channel::Event::Msg(command) = event {
                state.command(command);
            }
        })
        .is_err()
        || WaylandSource::new(connection, queue).insert(handle).is_err()
    {
        return;
    }
    while !state.exit && event_loop.dispatch(None, &mut state).is_ok() {}
}

/// The compositor, for the one surface the drag icon needs. Nothing of its events is used.
fn bind_compositor(globals: &GlobalList, queue: &QueueHandle<State>) -> Result<WlCompositor, sctk::reexports::client::globals::BindError> {
    globals.bind(queue, 1..=6, ())
}

impl ProvidesRegistryState for State {
    registry_handlers![SeatState];

    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
}

impl SeatHandler for State {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(&mut self, _: &Connection, queue_handle: &QueueHandle<Self>, wl_seat: WlSeat, capability: Capability) {
        if capability != Capability::Pointer {
            return;
        }
        let seat = self.seats.entry(wl_seat.id()).or_default();
        seat.pointer = self.seat_state.get_pointer(queue_handle, &wl_seat).ok();
        if seat.device.is_none() {
            seat.device = Some(self.manager.get_data_device(queue_handle, &wl_seat));
        }
    }

    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, wl_seat: WlSeat, capability: Capability) {
        if capability != Capability::Pointer {
            return;
        }
        if let Some(pointer) = self.seats.get_mut(&wl_seat.id()).and_then(|seat| seat.pointer.take())
            && pointer.version() >= 3
        {
            pointer.release();
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, wl_seat: WlSeat) {
        self.seats.remove(&wl_seat.id());
    }
}

impl PointerHandler for State {
    fn pointer_frame(&mut self, _: &Connection, _: &QueueHandle<Self>, pointer: &WlPointer, events: &[PointerEvent]) {
        let Some(seat_id) = pointer.data::<sctk::seat::pointer::PointerData>().map(|data| data.seat().id()) else { return };
        for event in events {
            if let PointerEventKind::Press { serial, .. } = event.kind
                && event.surface == self.surface
                && let Some(seat) = self.seats.get_mut(&seat_id)
            {
                seat.serial = serial;
                self.latest = Some(seat_id.clone());
            }
        }
    }
}

impl DataDeviceHandler for State {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64, _: &WlSurface) {}

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for State {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}

    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for State {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}

    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, mime: String, mut pipe: WritePipe) {
        if let Some(drag) = self.drag.as_ref().filter(|_| mime == MIME) {
            let _ = pipe.write_all(&drag.uri_list);
        }
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drag = None;
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {
        self.drag = None;
    }

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl Dispatch<WlCompositor, ()> for State {
    fn event(_: &mut Self, _: &WlCompositor, _: CompositorEvent, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlSurface, ()> for State {
    fn event(_: &mut Self, _: &WlSurface, _: SurfaceEvent, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WlBuffer, ()> for State {
    fn event(_: &mut Self, _: &WlBuffer, _: BufferEvent, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl ShmHandler for State {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

delegate_shm!(State);
delegate_seat!(State);
delegate_pointer!(State);
delegate_data_device!(State);
delegate_registry!(State);
