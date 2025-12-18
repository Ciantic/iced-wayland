use crate::futures::futures::{
    Future, Sink, StreamExt,
    channel::mpsc,
    task::{Context, Poll},
};
use crate::runtime::{Action, window};
use std::pin::Pin;

/// An event loop proxy with backpressure that implements `Sink`.
#[derive(Debug)]
pub struct Proxy<T: Send + 'static> {
    sender: mpsc::Sender<Action<T>>,
    wayland_event_sender: mpsc::UnboundedSender<Action<T>>,
}

impl<T: Send + 'static> Clone for Proxy<T> {
    fn clone(&self) -> Self {
        Self {
            sender: self.sender.clone(),
            wayland_event_sender: self.wayland_event_sender.clone(),
        }
    }
}

impl<T: Send + 'static> Proxy<T> {
    /// Creates a new [`Proxy`] and its corresponding worker.
    pub fn new(
        wayland_event_sender: mpsc::UnboundedSender<Action<T>>,
    ) -> (Self, impl Future<Output = ()>) {
        let (sender, mut receiver) = mpsc::channel(100);
        let wayland_event_sender_clone = wayland_event_sender.clone();

        let worker = async move {
            while let Some(action) = receiver.next().await {
                let _ = wayland_event_sender_clone.unbounded_send(action);
            }
        };

        (
            Self {
                sender,
                wayland_event_sender,
            },
            worker,
        )
    }

    /// Sends an [`Action`] to the [`Proxy`].
    pub fn send_action(&self, action: Action<T>) {
        let _ = self.wayland_event_sender.unbounded_send(action);
    }
}

impl<T: Send + 'static> iced_graphics::shell::Notifier for Proxy<T> {
    fn request_redraw(&self) {
        self.send_action(Action::Window(window::Action::RedrawAll));
    }

    fn invalidate_layout(&self) {
        self.send_action(Action::Window(window::Action::RelayoutAll));
    }
}

impl<T: Send + 'static> Sink<Action<T>> for Proxy<T> {
    type Error = mpsc::SendError;

    fn poll_ready(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        self.sender.poll_ready(cx)
    }

    fn start_send(
        mut self: Pin<&mut Self>,
        action: Action<T>,
    ) -> Result<(), Self::Error> {
        self.sender.start_send(action)
    }

    fn poll_flush(
        mut self: Pin<&mut Self>,
        cx: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        match self.sender.poll_ready(cx) {
            Poll::Ready(Err(ref e)) if e.is_disconnected() => {
                Poll::Ready(Ok(()))
            }
            x => x,
        }
    }

    fn poll_close(
        mut self: Pin<&mut Self>,
        _cx: &mut Context<'_>,
    ) -> Poll<Result<(), Self::Error>> {
        self.sender.disconnect();
        Poll::Ready(Ok(()))
    }
}
