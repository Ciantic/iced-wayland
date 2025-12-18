//! A windowing shell for Iced, on top of [`smithay-client-toolkit`].
//!
//! [`smithay-client-toolkit`]: https://github.com/smithay/client-toolkit

#![deny(missing_docs)]
#![cfg_attr(docsrs, feature(doc_cfg))]
#![allow(unsafe_code)]
use iced_program as program;
use program::core;
use program::graphics;
use program::runtime;
use runtime::futures;
use program::Program;

/// A clipboard that can be used to read and write text.
mod clipboard;

/// A module for converting between Wayland and Iced types.
mod conversion;

mod error;
mod proxy;
mod window;
mod delegate_containers;
mod delegate;

pub use clipboard::Clipboard;
pub use error::Error;
pub use proxy::Proxy;

use crate::core::theme::{self, Base as _};
use crate::core::time::Instant;
use crate::delegate::WaylandDelegate;
use crate::futures::{Executor, Runtime};
use crate::runtime::Action;
use crate::graphics::{Compositor, Shell, Viewport};
use crate::core::window::Id;
use crate::core::{Point, Size, renderer};
use crate::futures::futures::channel::mpsc;
use crate::futures::futures::channel::oneshot;
use crate::futures::futures::StreamExt;
use crate::futures::subscription;
use crate::graphics::compositor;
use crate::runtime::user_interface::{self, UserInterface};

use window::WindowManager;

use rustc_hash::FxHashMap;
use wayland_backend::client::ObjectId;
use wayland_client::Proxy as _;
use smithay_client_toolkit::shell::WaylandSurface;
use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle,
    RawDisplayHandle, RawWindowHandle, WaylandDisplayHandle,
    WaylandWindowHandle, WindowHandle,
};
use std::ptr::NonNull;

#[allow(dead_code)]
#[derive(Debug)]
enum Event<Message: 'static> {
    WaylandEvent(ObjectId, crate::core::Event),
    Action(Action<Message>),
    Exit,
}

#[allow(dead_code)]
#[derive(Debug)]
enum Control {
    Exit,
}

/// Runs a [`Program`] with the provided settings.
pub fn run<P>(program: P) -> Result<(), Error>
where
    P: Program + 'static,
    P::Theme: theme::Base,
    P::Renderer: compositor::Default,
    <P::Renderer as compositor::Default>::Compositor: Compositor<Renderer = P::Renderer> + 'static,
{
    run_with_compositor::<P, <P::Renderer as compositor::Default>::Compositor>(program)
}

/// Runs a [`Program`] with the provided settings and the given [`Compositor`].
pub fn run_with_compositor<P, C>(program_template: P) -> Result<(), Error>
where
    P: Program + 'static,
    C: Compositor<Renderer = P::Renderer> + 'static,
    P::Theme: theme::Base,
{
    let mut delegates = WaylandDelegate::new();

    let (wayland_event_sender, mut wayland_event_receiver) = mpsc::unbounded();
    delegates.event_sender = Some(wayland_event_sender.clone());

    let (action_sender, mut action_receiver) = mpsc::unbounded();
    let (proxy, worker) = Proxy::new(action_sender);

    let mut runtime = {
        let executor = P::Executor::new().map_err(Error::ExecutorCreationFailed)?;
        executor.spawn(worker);

        Runtime::new(executor, proxy.clone())
    };

    let template_settings = program_template.settings().clone();
    let window_settings = program_template.window();
    let (mut program, task) = runtime.enter(|| program::Instance::new(program_template));

    if let Some(stream) = runtime::task::into_stream(task) {
        runtime.run(stream);
    }

    runtime.track(subscription::into_recipes(
        runtime.enter(|| program.subscription().map(Action::Output)),
    ));

    let mut window_manager = WindowManager::new();
    let mut event_queue = delegates.event_queue.take().expect("Event queue already taken");

    let mut messages = Vec::new();
    let mut events = Vec::new();
    let mut compositor: Option<C> = None;
    let mut ui_caches = FxHashMap::default();
    let mut is_window_opening = false;
    let mut system_theme = theme::Mode::Light;
    let mut clipboard = Clipboard::new(delegates.get_clipboard());
    let mut window_id_map = FxHashMap::default();

    // Initial window open if needed
    if let Some(window_settings) = window_settings {
        let id = Id::unique();
        run_action(
            Action::Window(crate::runtime::window::Action::Open(
                id,
                window_settings,
                oneshot::channel().0,
            )),
            &program,
            &mut runtime,
            &mut compositor,
            &mut events,
            &mut messages,
            &mut clipboard,
            &mut window_manager,
            &mut ui_caches,
            &mut is_window_opening,
            &mut system_theme,
            &mut delegates,
            &wayland_event_sender,
            &mut window_id_map,
            &template_settings,
            proxy.clone(),
        );
    }

    loop {
        let mut user_interfaces = FxHashMap::default();

        // 1. Dispatch Wayland events
        let _ = event_queue
            .dispatch_pending(&mut delegates)
            .map_err(Error::DispatchError)?;

        // 2. Process Wayland events from delegates
        while let Ok(Some((object_id, event))) = wayland_event_receiver.try_next() {
            if let Some(id) = window_id_map.get(&object_id) {
                if let crate::core::Event::Window(crate::core::window::Event::CloseRequested) = event {
                    let exit_on_close_request = window_manager
                        .get(*id)
                        .map(|window| window.borrow().exit_on_close_request)
                        .unwrap_or(false);

                    if exit_on_close_request {
                        run_action(
                            Action::Window(crate::runtime::window::Action::Close(*id)),
                            &program,
                            &mut runtime,
                            &mut compositor,
                            &mut events,
                            &mut messages,
                            &mut clipboard,
                            &mut window_manager,
                            &mut ui_caches,
                            &mut is_window_opening,
                            &mut system_theme,
                            &mut delegates,
                            &wayland_event_sender,
                            &mut window_id_map,
                            &template_settings,
                            proxy.clone(),
                        );
                        continue;
                    }
                }

                events.push((*id, event));
            }
        }

        // 3. Process actions from proxy
        while let Ok(Some(action)) = action_receiver.try_next() {
            run_action(
                action,
                &program,
                &mut runtime,
                &mut compositor,
                &mut events,
                &mut messages,
                &mut clipboard,
                &mut window_manager,
                &mut ui_caches,
                &mut is_window_opening,
                &mut system_theme,
                &mut delegates,
                &wayland_event_sender,
                &mut window_id_map,
                &template_settings,
                proxy.clone(),
            );
        }

        // 4. Update program
        if !events.is_empty() || !messages.is_empty() {
            let actions = update(&mut program, &mut runtime, &mut messages);
            for action in actions {
                run_action(
                    action,
                    &program,
                    &mut runtime,
                    &mut compositor,
                    &mut events,
                    &mut messages,
                    &mut clipboard,
                    &mut window_manager,
                    &mut ui_caches,
                    &mut is_window_opening,
                    &mut system_theme,
                    &mut delegates,
                    &wayland_event_sender,
                    &mut window_id_map,
                    &template_settings,
                    proxy.clone(),
                );
            }
        }

        // 5. Redraw
        for (id, window_rc) in window_manager.iter() {
            let mut window = window_rc.borrow_mut();

            if !window.is_configured {
                continue;
            }

            let size = window.size;
            let scale_factor = window.scale_factor;
            let cursor_position = window.cursor_position;

            if let Some(compositor) = compositor.as_mut() {
                let mut window_events = Vec::new();
                events.retain(|(window_id, event)| {
                    if window_id == id {
                        window_events.push(event.clone());
                        false
                    } else {
                        true
                    }
                });

                window_events.push(crate::core::Event::Window(
                    crate::core::window::Event::RedrawRequested(Instant::now()),
                ));

                let ui = user_interfaces.entry(*id).or_insert_with(|| {
                    let cache = ui_caches.remove(id).unwrap_or_default();
                    build_user_interface(&program, cache, &mut window.renderer, size, *id)
                });

                let (state, _) = ui.update(
                    &window_events,
                    iced_core::mouse::Cursor::Available(cursor_position),
                    &mut window.renderer,
                    &mut clipboard,
                    &mut messages,
                );

                if let user_interface::State::Updated {
                    mouse_interaction, ..
                } = state
                {
                    delegates.set_cursor(
                        &window.surface.id(),
                        conversion::mouse_interaction(mouse_interaction),
                    );
                }

                let theme = program.theme(*id).unwrap_or_else(|| P::Theme::default(system_theme));

                ui.draw(
                    &mut window.renderer,
                    &theme,
                    &renderer::Style {
                        text_color: program.style(&theme).text_color,
                    },
                    iced_core::mouse::Cursor::Available(cursor_position),
                );

                let window = &mut *window;
                let renderer = &mut window.renderer;
                let surface = &mut window.wgpu_surface;

                let physical_size = (
                    (size.width * scale_factor as f32) as u32,
                    (size.height * scale_factor as f32) as u32,
                );

                if window.last_physical_size != Some(physical_size) {
                    compositor.configure_surface(
                        surface,
                        physical_size.0,
                        physical_size.1,
                    );

                    window.last_physical_size = Some(physical_size);
                }

                let _ = compositor.present(
                    renderer,
                    surface,
                    &Viewport::with_physical_size(
                        Size::new(physical_size.0, physical_size.1),
                        scale_factor as f32,
                    ),
                    program.style(&theme).background_color,
                    || {},
                );
            }
        }

        for (id, ui) in user_interfaces.drain() {
            let _ = ui_caches.insert(id, ui.into_cache());
        }

        // 6. Wait for next event
        if !messages.is_empty() || !events.is_empty() {
            let _ = event_queue
                .dispatch_pending(&mut delegates)
                .map_err(Error::DispatchError)?;
        } else {
            let _ = event_queue
                .blocking_dispatch(&mut delegates)
                .map_err(Error::DispatchError)?;
        }
    }
}

fn update<P: Program, E: crate::futures::Executor>(
    program: &mut program::Instance<P>,
    runtime: &mut Runtime<E, Proxy<P::Message>, Action<P::Message>>,
    messages: &mut Vec<P::Message>,
) -> Vec<Action<P::Message>>
where
    P::Theme: theme::Base,
{
    use crate::futures::futures;

    let mut actions = Vec::new();

    for message in messages.drain(..) {
        let task = runtime.enter(|| program.update(message));

        if let Some(mut stream) = runtime::task::into_stream(task) {
            let waker = futures::task::noop_waker_ref();
            let mut context = futures::task::Context::from_waker(waker);

            // Run immediately available actions synchronously (e.g. widget operations)
            loop {
                match runtime.enter(|| stream.poll_next_unpin(&mut context)) {
                    futures::task::Poll::Ready(Some(action)) => {
                        actions.push(action);
                    }
                    futures::task::Poll::Ready(None) => {
                        break;
                    }
                    futures::task::Poll::Pending => {
                        runtime.run(stream);
                        break;
                    }
                }
            }
        }
    }

    let subscription = runtime.enter(|| program.subscription());
    let recipes = subscription::into_recipes(subscription.map(Action::Output));

    runtime.track(recipes);

    actions
}

fn build_user_interface<'a, P: Program>(
    program: &'a program::Instance<P>,
    cache: user_interface::Cache,
    renderer: &mut P::Renderer,
    size: Size,
    _id: Id,
) -> UserInterface<'a, P::Message, P::Theme, P::Renderer>
where
    P::Theme: theme::Base,
{
    let view = program.view(_id);
    UserInterface::build(view, size, cache, renderer)
}

fn run_action<'a, P, C>(
    action: Action<P::Message>,
    _program: &'a program::Instance<P>,
    runtime: &mut Runtime<P::Executor, Proxy<P::Message>, Action<P::Message>>,
    compositor: &mut Option<C>,
    events: &mut Vec<(Id, crate::core::Event)>,
    messages: &mut Vec<P::Message>,
    _clipboard: &mut Clipboard,
    window_manager: &mut WindowManager<P, C>,
    ui_caches: &mut FxHashMap<Id, user_interface::Cache>,
    is_window_opening: &mut bool,
    _system_theme: &mut theme::Mode,
    delegates: &mut crate::delegate::WaylandDelegate,
    wayland_event_sender: &mpsc::UnboundedSender<(ObjectId, crate::core::Event)>,
    window_id_map: &mut FxHashMap<ObjectId, Id>,
    template_settings: &crate::core::Settings,
    shell_proxy: Proxy<P::Message>,
) where
    P: Program + 'static,
    C: Compositor<Renderer = P::Renderer> + 'static,
    P::Theme: theme::Base,
{
    match action {
        Action::Output(message) => {
            messages.push(message);
        }
        Action::Window(action) => match action {
            crate::runtime::window::Action::Open(id, settings, _channel) => {
                let (sctk_window, surface) = delegates.create_window();


                if compositor.is_none() {
                    let shell = Shell::new(shell_proxy);
                    let new_compositor = runtime
                        .block_on(C::new(
                            template_settings.clone().into(),
                            DisplayWrapper(delegates.conn.clone()),
                            WindowWrapper {
                                window: sctk_window.clone(),
                                connection: delegates.conn.clone(),
                            },
                            shell,
                        ))
                        .expect("Create compositor");

                    *compositor = Some(new_compositor);
                }

                let wgpu_surface = compositor.as_mut().unwrap().create_surface(
                    WindowWrapper {
                        window: sctk_window.clone(),
                        connection: delegates.conn.clone(),
                    },
                    settings.size.width as u32,
                    settings.size.height as u32,
                );

                let renderer = compositor.as_mut().unwrap().create_renderer();

                let window = window::Window {
                    container: window::SctkContainer::XdgWindow(sctk_window),
                    surface: surface.clone(),
                    wgpu_surface,
                    user_interface: None,
                    size: settings.size,
                    scale_factor: 1.0,
                    cursor_position: Point::ORIGIN,
                    modifiers: smithay_client_toolkit::seat::keyboard::Modifiers::default(),
                    renderer,
                    event_sender: wayland_event_sender.clone(),
                    is_configured: false,
                    last_physical_size: None,
                    exit_on_close_request: settings.exit_on_close_request,
                    last_text: None,
                };

                window_manager.insert(id, window);
                let window_rc = window_manager.get(id).unwrap().clone();
                delegates.push_window(window_rc);
                let _ = window_id_map.insert(surface.id(), id);

                surface.commit();

                *is_window_opening = true;
            }
            crate::runtime::window::Action::Close(id) => {
                let _ = ui_caches.remove(&id);

                if let Some(window_rc) = window_manager.remove(id) {
                    let window = window_rc.borrow();
                    let surface_id = window.surface.id();
                    let _ = window_id_map.remove(&surface_id);
                    delegates.remove_surface(&surface_id);
                    events.push((
                        id,
                        crate::core::Event::Window(crate::core::window::Event::Closed),
                    ));
                }

                if window_manager.is_empty() {
                    *compositor = None;
                }
            }
            _ => {}
        },
        _ => {}
    }
}

#[derive(Clone)]
struct DisplayWrapper(wayland_client::Connection);

impl HasDisplayHandle for DisplayWrapper {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let display_ptr = self.0.backend().display_ptr();

        let handle = WaylandDisplayHandle::new(
            NonNull::new(display_ptr as *mut _).expect("Display pointer is null"),
        );

        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::Wayland(handle))
        })
    }
}

#[derive(Clone)]
struct WindowWrapper {
    window: smithay_client_toolkit::shell::xdg::window::Window,
    connection: wayland_client::Connection,
}

impl HasWindowHandle for WindowWrapper {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let surface = self.window.wl_surface();
        let surface_ptr = surface.id().as_ptr();

        let handle = WaylandWindowHandle::new(
            NonNull::new(surface_ptr as *mut _).expect("Surface pointer is null"),
        );

        Ok(unsafe {
            WindowHandle::borrow_raw(RawWindowHandle::Wayland(handle))
        })
    }
}

impl HasDisplayHandle for WindowWrapper {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let display_ptr = self.connection.backend().display_ptr();

        let handle = WaylandDisplayHandle::new(
            NonNull::new(display_ptr as *mut _).expect("Display pointer is null"),
        );

        Ok(unsafe {
            DisplayHandle::borrow_raw(RawDisplayHandle::Wayland(handle))
        })
    }
}
