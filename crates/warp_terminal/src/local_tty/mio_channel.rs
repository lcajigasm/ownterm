use std::borrow::Cow;
use std::io;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::TrySendError;
use std::sync::{Arc, Mutex, Weak, mpsc};

use crate::writeable_pty::{InputPermit, Message};
use mio::{Token, Waker, event};

// Charge metadata too, so one-byte keypresses cannot create an unlimited number of nodes.
pub(super) const INPUT_LIMIT: usize = 16 * 1024 * 1024;
pub(super) const NODE_COST: usize = 256;
const INTERRUPT_RESERVE: usize = 4096;

type Envelope<T> = (T, Option<InputPermit>, Option<usize>);

enum Queued<T> {
    Ordered(Envelope<T>),
    Resize(Arc<Mutex<Option<T>>>),
}

impl<T> Queued<T> {
    fn into_envelope(self) -> Envelope<T> {
        match self {
            Self::Ordered(envelope) => envelope,
            Self::Resize(slot) => {
                let value = slot.lock().unwrap().take().expect("single receiver");
                (value, None, None)
            }
        }
    }
}

struct State<T> {
    waker: Option<Waker>,
    // The channel owns the slot. A disconnected receiver must invalidate it immediately.
    tail_resize: Weak<Mutex<Option<T>>>,
}

/// Create a [`Sender`] and [`Receiver`] pair, for sending messages into a
/// [`mio`]-managed event loop.
pub fn channel<T>() -> (Sender<T>, Receiver<T>) {
    let (tx, rx) = mpsc::channel();

    let state = Arc::new(Mutex::new(State {
        waker: None,
        tail_resize: Weak::new(),
    }));

    (
        Sender {
            state: state.clone(),
            used: Arc::default(),
            tx,
        },
        Receiver { state, rx },
    )
}

/// An [`mpsc::Receiver`] wrapper.
///
/// It implements [`event::Source`] so that it can be registered with a
/// [`mio::poll::Poll`]. It ignores the [`mio::Interest`], producing readable
/// events even if read interest is not registered. Deregistering and registering again with a
/// different poll is supported, so one channel can outlive the event loop draining it.
pub struct Receiver<T> {
    state: Arc<Mutex<State<T>>>,
    rx: mpsc::Receiver<Queued<T>>,
}

impl<T> Receiver<T> {
    pub(super) fn wake(&self) {
        if let Some(waker) = &self.state.lock().unwrap().waker {
            let _ = waker.wake();
        }
    }

    /// Try to receive a value. It works just like [`mpsc::Receiver::try_recv`].
    pub fn try_recv(&self) -> Result<T, mpsc::TryRecvError> {
        self.try_recv_reserved().map(|(value, _, _)| value)
    }

    pub(super) fn try_recv_reserved(&self) -> Result<Envelope<T>, mpsc::TryRecvError> {
        self.rx.try_recv().map(Queued::into_envelope)
    }
}

impl<T> event::Source for Receiver<T> {
    fn register(
        &mut self,
        registry: &mio::Registry,
        token: Token,
        _: mio::Interest,
    ) -> io::Result<()> {
        let mut state = self.state.lock().unwrap();

        let waker = Waker::new(registry, token)?;
        // The retiring loop may have consumed the wake for queued messages after a
        // ShutdownForReplacement. Probe the receiver once on every registration.
        waker.wake()?;
        state.waker = Some(waker);

        Ok(())
    }

    fn reregister(
        &mut self,
        _registry: &mio::Registry,
        _token: Token,
        _: mio::Interest,
    ) -> io::Result<()> {
        // Not actually supported, so we do nothing.
        Ok(())
    }

    fn deregister(&mut self, _: &mio::Registry) -> io::Result<()> {
        // Messages sent from here on are delivered by the wake performed on the next registration.
        self.state.lock().unwrap().waker = None;
        Ok(())
    }
}

/// An [`mpsc::Sender`] wrapper.
pub struct Sender<T> {
    state: Arc<Mutex<State<T>>>,
    used: Arc<AtomicUsize>,
    tx: mpsc::Sender<Queued<T>>,
}

impl Sender<Message> {
    /// Reserve a complete command before changing the line editor or starting its block.
    pub fn reserve_input(&self, bytes: usize) -> Option<InputPermit> {
        self.reserve(bytes, INPUT_LIMIT)
    }

    fn reserve(&self, bytes: usize, limit: usize) -> Option<InputPermit> {
        let charge = bytes.checked_add(NODE_COST)?;
        let mut used = self.used.load(Ordering::Relaxed);
        loop {
            let total = used.checked_add(charge).filter(|total| *total <= limit)?;
            match self
                .used
                .compare_exchange_weak(used, total, Ordering::Relaxed, Ordering::Relaxed)
            {
                Ok(_) => break,
                Err(current) => used = current,
            }
        }
        Some(InputPermit {
            used: self.used.clone(),
            charge,
            interrupt_guard: None,
        })
    }

    pub fn send_agent_interrupt(
        &self,
        guard: Box<dyn Fn() -> bool + Send + Sync>,
    ) -> Result<(), TrySendError<Message>> {
        let interrupt = Message::Input(Cow::Borrowed(b"\x03"));
        let Some(mut permit) = self.reserve(1, INPUT_LIMIT + INTERRUPT_RESERVE) else {
            return Err(TrySendError::Full(interrupt));
        };
        permit.interrupt_guard = Some(guard);
        self.enqueue((interrupt, Some(permit), None))
    }

    /// Keep a shell's kill-buffer chord and command together, but issue distinct writes.
    pub fn send_reserved(
        &self,
        mut bytes: Cow<'static, [u8]>,
        split: Option<usize>,
        permit: InputPermit,
    ) -> Result<(), TrySendError<Message>> {
        if !Arc::ptr_eq(&permit.used, &self.used) || bytes.len() > permit.charge - NODE_COST {
            return Err(TrySendError::Full(Message::Input(bytes)));
        }
        if let Cow::Owned(buffer) = &mut bytes {
            buffer.shrink_to_fit();
        }
        self.enqueue((Message::Input(bytes), Some(permit), split))
    }

    /// Never wait for PTY capacity. Control messages remain deliverable during saturation.
    pub fn send(&self, message: Message) -> Result<(), TrySendError<Message>> {
        let permit = match &message {
            Message::Input(bytes) => {
                let limit = if &bytes[..] == b"\x03" {
                    INPUT_LIMIT + INTERRUPT_RESERVE
                } else {
                    INPUT_LIMIT
                };
                let size = match bytes {
                    Cow::Borrowed(bytes) => bytes.len(),
                    Cow::Owned(buffer) => buffer.capacity(),
                };
                let Some(permit) = self.reserve(size, limit) else {
                    return Err(TrySendError::Full(message));
                };
                Some(permit)
            }
            Message::Resize(_)
            | Message::ChildExited
            | Message::Shutdown
            | Message::ShutdownForReplacement => None,
        };
        self.enqueue((message, permit, None))
    }

    fn enqueue(&self, envelope: Envelope<Message>) -> Result<(), TrySendError<Message>> {
        let mut state = self.state.lock().unwrap();
        // Serialize tail replacement with all sends, including those from cloned handles.
        // Never move a resize across input, a shell replacement or another control event.
        let queued = if matches!(envelope.0, Message::Resize(_)) {
            if let Some(slot) = state.tail_resize.upgrade()
                && let Some(pending) = slot.lock().unwrap().as_mut()
            {
                *pending = envelope.0;
                return Ok(());
            }
            let slot = Arc::new(Mutex::new(Some(envelope.0)));
            state.tail_resize = Arc::downgrade(&slot);
            Queued::Resize(slot)
        } else {
            state.tail_resize = Weak::new();
            Queued::Ordered(envelope)
        };
        self.tx.send(queued).map_err(|mpsc::SendError(queued)| {
            TrySendError::Disconnected(queued.into_envelope().0)
        })?;
        if let Some(waker) = &state.waker {
            let _ = waker.wake();
        }

        Ok(())
    }
}

impl<T> Clone for Sender<T> {
    fn clone(&self) -> Self {
        Self {
            state: self.state.clone(),
            tx: self.tx.clone(),
            used: self.used.clone(),
        }
    }
}

#[cfg(test)]
#[path = "mio_channel_tests.rs"]
mod tests;
