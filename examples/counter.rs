
use iced_core::Element;
use iced_core::window;
use iced_core::theme::Theme;
use iced_program::Program;
use iced_runtime::Task;
use iced_widget::text_input;
use iced_widget::{button, column, text};
use iced_wayland::run;
use log::trace;

#[derive(Debug, Clone, Default)]
struct Counter {
    count: i32,
    some_text: String,
    second_window: Option<window::Id>,
}

#[derive(Debug, Clone)]
enum Message {
    Increment,
    Decrement,
    InputChanged(String),
    OpenSecondWindow,
    CloseSecondWindow,
    WindowOpened(window::Id),
}

impl Program for Counter {
    type State = Self;
    type Message = Message;
    type Theme = Theme;
    type Renderer = iced_renderer::Renderer;
    type Executor = iced_futures::backend::default::Executor;

    fn name() -> &'static str {
        "Counter"
    }

    fn settings(&self) -> iced_core::Settings {
        iced_core::Settings::default()
    }

    fn window(&self) -> Option<window::Settings> {
        Some(window::Settings::default())
    }

    fn boot(&self) -> (Self::State, Task<Self::Message>) {
        (Counter::default(), Task::none())
    }

    fn update(&self, state: &mut Self::State, message: Self::Message) -> Task<Self::Message> {
        match message {
            Message::Increment => state.count += 1,
            Message::Decrement => state.count -= 1,
            Message::InputChanged(content) => state.some_text = content,
            Message::OpenSecondWindow => {
                let (id, task) = iced_runtime::window::open(window::Settings {
                    size: iced_core::Size::new(300.0, 200.0),
                    ..window::Settings::default()
                });
                state.second_window = Some(id);

                return task.map(Message::WindowOpened);
            }
            Message::CloseSecondWindow => {
                if let Some(id) = state.second_window.take() {
                    return iced_runtime::window::close(id);
                }
            }
            Message::WindowOpened(_) => {}
        }
        Task::none()
    }

    fn view<'a>(
        &self,
        state: &'a Self::State,
        window: window::Id,
    ) -> Element<'a, Self::Message, Self::Theme, Self::Renderer> {
        if Some(window) == state.second_window {
            return column![
                text("This is the second window!"),
                button("Close").on_press(Message::CloseSecondWindow),
            ]
            .spacing(20)
            .into();
        }

        column![
            button("Increment").on_press(Message::Increment),
            text(state.count),
            button("Decrement").on_press(Message::Decrement),
            text_input("Some text input", &state.some_text)
                .on_input(Message::InputChanged),
            text(&state.some_text),
            button("Open Window").on_press(Message::OpenSecondWindow),
        ]
        .spacing(20)
        .into()
    }
}

// These tests are meant to be run manually, as they open windows.

fn main() {
    unsafe { std::env::set_var("RUST_LOG", "iced_wayland=trace") };    
    env_logger::init();    
    trace!("StartCaused test: opens_a_window");
    let _ = run(Counter::default());
}