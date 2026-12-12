//! The DDC thread.
//!
//! All monitor traffic happens here, so that a slow or silent monitor never
//! freezes the interface. The loop itself is `mondeck_core::worker::run`;
//! this module only gives it a thread and the real hardware.

use std::io;
use std::sync::mpsc::{self, Sender};
use std::thread::JoinHandle;

use mondeck_core::config::Config;
use mondeck_core::engine::Engine;
use mondeck_core::worker::{self, Command, Event};
use mondeck_win::ddc::WinBackend;

pub struct Worker {
    sender: Sender<Command>,
    thread: Option<JoinHandle<()>>,
}

impl Worker {
    /// Starts the thread. `notify` is called on it for every event.
    pub fn spawn(config: Config, notify: impl FnMut(Event) + Send + 'static) -> io::Result<Self> {
        let (sender, receiver) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("ddc".to_owned())
            .spawn(move || {
                // Monitor handles are created here and never leave this thread.
                worker::run(Engine::new(WinBackend, config), receiver, notify);
            })?;
        Ok(Self {
            sender,
            thread: Some(thread),
        })
    }

    pub fn send(&self, command: Command) {
        if self.sender.send(command).is_err() {
            log::error!("the DDC thread is gone");
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        // The thread may already be gone; then there is nobody to tell.
        let _ = self.sender.send(Command::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
