// SPDX-License-Identifier: GPL-3.0-or-later
//! Serial port I/O kept off the hub lock.
//!
//! The telemetry tick runs under the hub lock, and every UI command waits
//! on that lock. On a serial port every call can block for seconds: the
//! open (a board restarting), a read, a write or the close (a Bluetooth
//! serial port with no device behind it, whose driver keeps a call until
//! its own connect attempt gives up). So nothing here touches the port on
//! the caller's thread:
//!
//! - [`PortOpener`] closes the old port and opens a new one on its own
//!   thread, one attempt at a time; the tick polls for the result.
//! - [`PortLink`] owns an open port with a reader and a writer thread; the
//!   tick takes what was read and queues what to write (a bounded queue:
//!   a frame that does not fit is dropped, never waited for).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// A port the link's threads can read and write from two threads at once.
pub trait PortIo: Send + Sync + 'static {
    /// Reads what is there, waiting at most the port's read timeout
    /// (`Err(TimedOut)` or `Ok(0)` when nothing came).
    ///
    /// # Errors
    /// The port failed (the device is gone).
    fn read_some(&self, buf: &mut [u8]) -> std::io::Result<usize>;
    /// Writes part of `buf`, waiting at most the port's write timeout.
    ///
    /// # Errors
    /// The port failed, or the write timed out (`TimedOut`).
    fn write_some(&self, buf: &[u8]) -> std::io::Result<usize>;
}

impl PortIo for serial2::SerialPort {
    fn read_some(&self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.read(buf)
    }
    fn write_some(&self, buf: &[u8]) -> std::io::Result<usize> {
        self.write(buf)
    }
}

/// Frames waiting to be written; more are dropped (the link is stalled).
pub const WRITE_QUEUE: usize = 64;
/// Chunks read and not taken yet; more are dropped.
const READ_QUEUE: usize = 1024;

/// An open port served by a reader and a writer thread.
///
/// Dropping it only tells the threads to stop: the port closes on
/// whichever of them ends last, never on the dropping thread.
pub struct PortLink {
    tx: Option<SyncSender<Vec<u8>>>,
    rx: Receiver<Vec<u8>>,
    stop: Arc<AtomicBool>,
    dead: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl PortLink {
    /// Starts the reader and writer threads on `port`.
    ///
    /// # Errors
    /// A thread could not be started.
    pub fn start<P: PortIo>(port: P) -> std::io::Result<Self> {
        let port = Arc::new(port);
        let stop = Arc::new(AtomicBool::new(false));
        let dead = Arc::new(AtomicBool::new(false));
        let (read_tx, rx) = mpsc::sync_channel::<Vec<u8>>(READ_QUEUE);
        let (tx, write_rx) = mpsc::sync_channel::<Vec<u8>>(WRITE_QUEUE);
        let reader = {
            let (port, stop, dead) = (Arc::clone(&port), Arc::clone(&stop), Arc::clone(&dead));
            std::thread::Builder::new()
                .name("port-read".into())
                .spawn(move || read_loop(&*port, &stop, &dead, &read_tx))?
        };
        let writer = {
            let (stop, dead) = (Arc::clone(&stop), Arc::clone(&dead));
            std::thread::Builder::new()
                .name("port-write".into())
                .spawn(move || write_loop(&*port, &stop, &dead, &write_rx))
        };
        let writer = match writer {
            Ok(w) => w,
            Err(e) => {
                stop.store(true, Ordering::Relaxed);
                return Err(e);
            }
        };
        Ok(Self {
            tx: Some(tx),
            rx,
            stop,
            dead,
            threads: vec![reader, writer],
        })
    }

    /// Queues `bytes` for the writer. Never blocks.
    ///
    /// # Errors
    /// The queue is full (the frame is dropped) or the port is gone.
    pub fn send(&self, bytes: Vec<u8>) -> Result<(), String> {
        let Some(tx) = self.tx.as_ref() else {
            return Err("serial port closed".into());
        };
        match tx.try_send(bytes) {
            Ok(()) => Ok(()),
            Err(TrySendError::Full(_)) => {
                Err("serial write queue full (the port is not taking data); frame dropped".into())
            }
            Err(TrySendError::Disconnected(_)) => Err("serial port closed".into()),
        }
    }

    /// Hands every chunk read since the last call to `f`. Never blocks.
    pub fn receive(&self, mut f: impl FnMut(&[u8])) {
        while let Ok(chunk) = self.rx.try_recv() {
            f(&chunk);
        }
    }

    /// The port failed (unplugged, the board restarted): the link is to be
    /// replaced.
    pub fn is_dead(&self) -> bool {
        self.dead.load(Ordering::Relaxed)
    }

    /// Stops the threads and waits for them, so the port is closed when
    /// this returns. Blocks as long as a stuck read or write: call it on a
    /// thread of its own.
    pub fn close_and_wait(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.tx = None;
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

impl std::fmt::Debug for PortLink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PortLink")
            .field("dead", &self.is_dead())
            .finish_non_exhaustive()
    }
}

impl Drop for PortLink {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        // The sender goes with `self`: the writer wakes and ends.
    }
}

fn read_loop<P: PortIo + ?Sized>(
    port: &P,
    stop: &AtomicBool,
    dead: &AtomicBool,
    out: &SyncSender<Vec<u8>>,
) {
    let mut buf = [0u8; 1024];
    while !stop.load(Ordering::Relaxed) {
        match port.read_some(&mut buf) {
            Ok(0) => std::thread::sleep(Duration::from_millis(1)),
            Ok(n) => match out.try_send(buf[..n].to_vec()) {
                Ok(()) | Err(TrySendError::Full(_)) => {}
                Err(TrySendError::Disconnected(_)) => return,
            },
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(_) => {
                dead.store(true, Ordering::Relaxed);
                return;
            }
        }
    }
}

fn write_loop<P: PortIo + ?Sized>(
    port: &P,
    stop: &AtomicBool,
    dead: &AtomicBool,
    queue: &Receiver<Vec<u8>>,
) {
    for bytes in queue {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        let mut rest = bytes.as_slice();
        while !rest.is_empty() {
            match port.write_some(rest) {
                Ok(0) => break,
                Ok(n) => rest = &rest[n..],
                // Not taken within the write timeout: drop this frame.
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => break,
                Err(_) => {
                    dead.store(true, Ordering::Relaxed);
                    return;
                }
            }
        }
    }
}

/// The function that opens a port by name (`serial2` in the app, a fake in
/// tests). It runs on the opener's thread.
pub type OpenFn<P> = Arc<dyn Fn(&str) -> std::io::Result<P> + Send + Sync>;

/// The result of a finished attempt.
pub struct Opened<P> {
    /// The port, or why it could not be opened.
    pub result: std::io::Result<P>,
    /// A working port was held (and closed) when the attempt started.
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

    /// Starts opening `name` on a new thread, first closing `old` there
    /// and waiting until it is closed (Windows refuses a second open of a
    /// port still held). `had`: `old` was a working port (reported back in
    /// [`Opened::had`]).
    ///
    /// # Errors
    /// An attempt is already running, or no thread could start: nothing is
    /// started and `old` is handed back.
    pub fn start(
        &mut self,
        name: &str,
        old: Option<PortLink>,
        had: bool,
    ) -> Result<(), Option<PortLink>> {
        if self.busy() {
            return Err(old);
        }
        let (tx, rx) = mpsc::channel();
        let open = Arc::clone(&self.open);
        let name = name.to_string();
        // Shared so the old link comes back if no thread can start.
        let old = Arc::new(Mutex::new(old));
        let in_thread = Arc::clone(&old);
        let spawned = std::thread::Builder::new()
            .name("port-open".into())
            .spawn(move || {
                let old = in_thread.lock().ok().and_then(|mut o| o.take());
                if let Some(link) = old {
                    link.close_and_wait();
                }
                // The receiver may be gone (the source was closed): the
                // port is then dropped here.
                let _ = tx.send(open(&name));
            });
        match spawned {
            Ok(_) => {
                self.pending = Some((rx, had));
                Ok(())
            }
            Err(_) => Err(old.lock().ok().and_then(|mut o| o.take())),
        }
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
