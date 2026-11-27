// SPDX-License-Identifier: GPL-3.0-or-later
//! Opens a port on its own thread and hands it back when it is ready.
//!
//! Opening a serial port can block for seconds (a board restarting, a
//! Bluetooth serial port on Windows). The telemetry tick runs under the
//! hub lock, and every UI command waits on that lock: an open done there
//! freezes the window. So the tick only starts an attempt and later polls
//! for its result; at most one attempt runs at a time.

use std::sync::Arc;
use std::sync::mpsc::{self, Receiver, TryRecvError};

/// The function that opens a port by name (`serial2` in the app, a fake in
/// tests). It runs on the opener's thread.
pub type OpenFn<P> = Arc<dyn Fn(&str) -> std::io::Result<P> + Send + Sync>;

/// The result of a finished attempt.
pub struct Opened<P> {
    /// The port, or why it could not be opened.
    pub result: std::io::Result<P>,
    /// A port was held (and closed) when the attempt started.
    pub had: bool,
}

/// One port's opener: at most one attempt in flight.
pub struct PortOpener<P> {
    open: OpenFn<P>,
    /// The attempt in flight and whether a port was held when it started.
    pending: Option<(Receiver<std::io::Result<P>>, bool)>,
}

impl<P: Send + 'static> PortOpener<P> {
    /// An opener that calls `open`.
    pub fn new(open: OpenFn<P>) -> Self {
        Self {
            open,
            pending: None,
        }
    }

    /// An attempt is running.
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }

    /// Starts opening `name` on a new thread, closing `old` there first
    /// (Windows refuses a second open of a port still held).
    ///
    /// # Errors
    /// An attempt is already running: nothing is started and `old` is
    /// handed back.
    pub fn start(&mut self, name: &str, old: Option<P>) -> Result<(), Option<P>> {
        if self.busy() {
            return Err(old);
        }
        let had = old.is_some();
        let (tx, rx) = mpsc::channel();
        let open = Arc::clone(&self.open);
        let name = name.to_string();
        let spawned = std::thread::Builder::new()
            .name("port-open".into())
            .spawn(move || {
                drop(old);
                // The receiver may be gone (the source was closed): the
                // port is then dropped here.
                let _ = tx.send(open(&name));
            });
        match spawned {
            Ok(_) => self.pending = Some((rx, had)),
            Err(e) => {
                // No thread: report the failure as the attempt's result.
                let (tx, rx) = mpsc::channel();
                let _ = tx.send(Err(e));
                self.pending = Some((rx, had));
            }
        }
        Ok(())
    }

    /// The finished attempt, if there is one; `None` while it runs or when
    /// none was started. Never blocks.
    pub fn poll(&mut self) -> Option<Opened<P>> {
        let (rx, had) = self.pending.as_ref()?;
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => {
                Err(std::io::Error::other("the port opener thread ended"))
            }
        };
        let had = *had;
        self.pending = None;
        Some(Opened { result, had })
    }
}
