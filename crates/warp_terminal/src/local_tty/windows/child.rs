use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicUsize, Ordering};

use mio::event::Source;
use mio::{Interest, Registry, Token};
use parking_lot::Mutex;
use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
use windows::Win32::System::Threading::{
    INFINITE, RegisterWaitForSingleObject, UnregisterWaitEx, WT_EXECUTEINWAITTHREAD,
    WT_EXECUTEONLYONCE,
};

use crate::local_tty::mio_channel;
use crate::local_tty::windows::ShareableHandle;
use crate::writeable_pty::Message;

// A wait can be cancelled before the callback runs or race with process exit. Use an opaque
// identifier so both paths can retire the sender without sharing ownership of a raw pointer.
static SENDERS: LazyLock<Mutex<HashMap<usize, mio_channel::Sender<Message>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static NEXT_ID: AtomicUsize = AtomicUsize::new(1);

extern "system" fn child_exit_callback(ctx: *mut c_void, timed_out: bool) {
    let sender = SENDERS.lock().remove(&(ctx as usize));
    if let Some(sender) = sender
        && !timed_out
    {
        let _ = sender.send(Message::ChildExited);
    }
}

pub(super) struct ChildExitWatcher {
    wait_handle: ShareableHandle,
    id: usize,
}

impl ChildExitWatcher {
    pub fn new(
        child_handle: HANDLE,
        event_loop_tx: mio_channel::Sender<Message>,
    ) -> windows::core::Result<ChildExitWatcher> {
        let mut wait_handle = HANDLE::default();
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        SENDERS.lock().insert(id, event_loop_tx);
        if let Err(error) = unsafe {
            RegisterWaitForSingleObject(
                &mut wait_handle,
                child_handle,
                Some(child_exit_callback),
                Some(std::ptr::without_provenance(id)),
                INFINITE,
                WT_EXECUTEINWAITTHREAD | WT_EXECUTEONLYONCE,
            )
        } {
            SENDERS.lock().remove(&id);
            return Err(error);
        }

        Ok(ChildExitWatcher {
            wait_handle: ShareableHandle(wait_handle),
            id,
        })
    }
}

impl Source for ChildExitWatcher {
    fn register(
        &mut self,
        _registry: &Registry,
        _token: Token,
        _interest: Interest,
    ) -> std::io::Result<()> {
        // Nothing to do.
        Ok(())
    }

    fn reregister(
        &mut self,
        _registry: &Registry,
        _token: Token,
        _interest: Interest,
    ) -> std::io::Result<()> {
        // Nothing to do.
        Ok(())
    }

    fn deregister(&mut self, _registry: &Registry) -> std::io::Result<()> {
        // Nothing to do.
        Ok(())
    }
}

impl Drop for ChildExitWatcher {
    fn drop(&mut self) {
        SENDERS.lock().remove(&self.id);
        // Wait for any in-flight callback before the process handle can close.
        if let Err(error) =
            unsafe { UnregisterWaitEx(self.wait_handle.0, Some(INVALID_HANDLE_VALUE)) }
        {
            log::warn!("Failed to unregister child exit watcher: {error}");
        }
    }
}

#[cfg(test)]
#[path = "child_tests.rs"]
mod tests;
