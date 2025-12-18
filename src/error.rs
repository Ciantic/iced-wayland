use crate::futures::futures;
use crate::graphics;

/// An error that occurred while running an application.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The futures executor could not be created.
    #[error("the futures executor could not be created")]
    ExecutorCreationFailed(futures::io::Error),

    /// The application window could not be created.
    #[error("the application window could not be created")]
    WindowCreationFailed(Box<dyn std::error::Error + Send + Sync>),

    /// The application graphics context could not be created.
    #[error("the application graphics context could not be created")]
    GraphicsCreationFailed(graphics::Error),

    /// The graphics adapter could not be found.
    #[error("the graphics adapter could not be found")]
    GraphicsAdapterNotFound,

    /// A Wayland error occurred.
    #[error("a wayland error occurred: {0}")]
    WaylandError(#[from] wayland_client::backend::WaylandError),

    /// A Wayland connection error occurred.
    #[error("a wayland connection error occurred: {0}")]
    ConnectError(#[from] wayland_client::ConnectError),

    /// A Wayland global error occurred.
    #[error("a wayland global error occurred: {0}")]
    GlobalError(#[from] wayland_client::globals::GlobalError),

    /// A Wayland bind error occurred.
    #[error("a wayland bind error occurred: {0}")]
    BindError(#[from] wayland_client::globals::BindError),

    /// A Wayland dispatch error occurred.
    #[error("a wayland dispatch error occurred: {0}")]
    DispatchError(#[from] wayland_client::DispatchError),
}

impl From<graphics::Error> for Error {
    fn from(error: graphics::Error) -> Error {
        Error::GraphicsCreationFailed(error)
    }
}
