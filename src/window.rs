use crate::core::theme;
use crate::core::window::Id;
use crate::core::{Point, Size};
use crate::delegate_containers::{
    BaseTrait, CompositorHandlerContainer, KeyboardHandlerContainer,
    PointerHandlerContainer, WindowContainer,
};
use crate::graphics::Compositor;
use crate::program::Program;
use crate::runtime::user_interface::UserInterface;
use crate::conversion;

use log::trace;
use smithay_client_toolkit::reexports::client::protocol::wl_surface::WlSurface;
use smithay_client_toolkit::seat::keyboard::{KeyEvent, Modifiers};
use smithay_client_toolkit::seat::pointer::PointerEvent;
use smithay_client_toolkit::shell::wlr_layer::LayerSurface;
use smithay_client_toolkit::shell::xdg::window::Window as SctkWindow;
use smithay_client_toolkit::shell::xdg::window::WindowConfigure;
use wayland_backend::client::ObjectId;
use wayland_client::Proxy;
use wayland_client::protocol::wl_output::{Transform, WlOutput};

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

/// A manager for Wayland windows.
pub struct WindowManager<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    entries: BTreeMap<Id, Rc<RefCell<Window<P, C>>>>,
}

impl<P, C> WindowManager<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    /// Creates a new [`WindowManager`].
    pub fn new() -> Self {
        Self {
            entries: BTreeMap::new(),
        }
    }

    /// Returns an iterator over the windows.
    pub fn iter(&self) -> impl Iterator<Item = (&Id, &Rc<RefCell<Window<P, C>>>)> {
        self.entries.iter()
    }

    /// Returns the window with the given [`Id`].
    pub fn get(&self, id: Id) -> Option<&Rc<RefCell<Window<P, C>>>> {
        self.entries.get(&id)
    }

    /// Inserts a new window.
    pub fn insert(&mut self, id: Id, window: Window<P, C>) {
        let _ = self.entries.insert(id, Rc::new(RefCell::new(window)));
    }

    /// Removes the window with the given [`Id`].
    pub fn remove(&mut self, id: Id) -> Option<Rc<RefCell<Window<P, C>>>> {
        self.entries.remove(&id)
    }

    /// Returns true if there are no windows.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

pub enum SctkContainer {
    XdgWindow(SctkWindow),
    Layer(LayerSurface),
    Popup(smithay_client_toolkit::shell::xdg::popup::Popup),
    Subsurface(smithay_client_toolkit::reexports::client::protocol::wl_subsurface::WlSubsurface),
}

/// A Wayland window.
pub struct Window<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    /// The SCTK window-like type.
    pub container: SctkContainer,
    /// The Wayland surface.
    pub surface: WlSurface,
    /// The wgpu surface.
    pub wgpu_surface: C::Surface,
    /// The user interface.
    pub user_interface: Option<UserInterface<'static, P::Message, P::Theme, P::Renderer>>,
    /// The current size.
    pub size: Size,
    /// The current scale factor.
    pub scale_factor: f64,
    /// The current mouse position.
    pub cursor_position: Point,
    /// The current keyboard modifiers.
    pub modifiers: smithay_client_toolkit::seat::keyboard::Modifiers,
    /// The renderer.
    pub renderer: P::Renderer,
    /// The event sender.
    pub event_sender: crate::futures::futures::channel::mpsc::UnboundedSender<(
        wayland_backend::client::ObjectId,
        crate::core::Event,
    )>,
    /// Whether the window has been configured.
    pub is_configured: bool,
    /// The last physical size.
    pub last_physical_size: Option<(u32, u32)>,
    /// Whether the window should exit when the close button is pressed.
    pub exit_on_close_request: bool,
    /// The last text produced by a key press.
    pub last_text: Option<String>,
}

impl<P, C> CompositorHandlerContainer for Window<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    fn scale_factor_changed(&mut self, new_factor: i32) {
        self.scale_factor = new_factor as f64;
        self.surface.set_buffer_scale(new_factor);
        self.surface.commit();
    }

    fn transform_changed(&mut self, _new_transform: &Transform) {}

    fn frame(&mut self, _time: u32) {}

    fn surface_enter(&mut self, _output: &WlOutput) {}

    fn surface_leave(&mut self, _output: &WlOutput) {}
}

impl<P, C> KeyboardHandlerContainer for Window<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    fn enter(&mut self) {}

    fn leave(&mut self) {}

    fn press_key(&mut self, event: &KeyEvent) {
        if let Some(text) = &event.utf8 {
            self.last_text = Some(text.clone());
        }

        if let Some(iced_event) = conversion::key_event(event, self.modifiers, true, false, None) {
            let _ = self
                .event_sender
                .unbounded_send((self.surface.id(), iced_event));
        }
    }

    fn release_key(&mut self, event: &KeyEvent) {
        if let Some(iced_event) = conversion::key_event(event, self.modifiers, false, false, None) {
            let _ = self
                .event_sender
                .unbounded_send((self.surface.id(), iced_event));
        }
    }

    fn update_modifiers(&mut self, modifiers: &Modifiers) {
        self.modifiers = *modifiers;

        let _ = self.event_sender.unbounded_send((
            self.surface.id(),
            crate::core::Event::Keyboard(crate::core::keyboard::Event::ModifiersChanged(
                conversion::modifiers(*modifiers),
            )),
        ));
    }

    fn repeat_key(&mut self, event: &KeyEvent) {
        if let Some(iced_event) =
            conversion::key_event(event, self.modifiers, true, true, self.last_text.clone())
        {
            let _ = self
                .event_sender
                .unbounded_send((self.surface.id(), iced_event));
        }
    }
}

impl<P, C> PointerHandlerContainer for Window<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    fn pointer_frame(&mut self, event: &PointerEvent) {
        self.cursor_position = Point::new(event.position.0 as f32, event.position.1 as f32);

        if let Some(iced_event) = conversion::pointer_event(event) {
            let _ = self
                .event_sender
                .unbounded_send((self.surface.id(), iced_event));
        }
    }
}

impl<P, C> BaseTrait for Window<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    fn get_object_id(&self) -> ObjectId {
        self.surface.id()
    }
}

impl<P, C> WindowContainer for Window<P, C>
where
    P: Program,
    C: Compositor<Renderer = P::Renderer>,
    P::Theme: theme::Base,
{
    fn configure(&mut self, configure: &WindowConfigure) {
        trace!("Window configured: {:?}", configure.new_size);
        self.is_configured = true;
        let (width, height) = configure.new_size;
        if let (Some(width), Some(height)) = (width, height) {
            self.size = Size::new(width.get() as f32, height.get() as f32);

            let _ = self.event_sender.unbounded_send((
                self.surface.id(),
                crate::core::Event::Window(crate::core::window::Event::Resized(self.size)),
            ));
        }
    }

    fn request_close(&mut self) {
        let _ = self.event_sender.unbounded_send((
            self.surface.id(),
            crate::core::Event::Window(crate::core::window::Event::CloseRequested),
        ));
    }

    fn allowed_to_close(&self) -> bool {
        false
    }
}
