use super::*;
use std::sync::{Condvar, Mutex, MutexGuard};

use crate::views::test_support::TIMEOUT;

/// What a [`FakeDisk`] does with the next writes, and what it was asked to write.
#[derive(Default)]
struct Disk {
    /// Writes that still fail before the disk works again.
    failures: u32,
    /// Writes wait while this is set.
    held: bool,
    /// Every write that began: the file and its bytes.
    begun: Vec<FileBytes>,
    /// Writes in progress now, and the most there ever were at once.
    active: u32,
    most_active: u32,
    /// The names of the threads that wrote.
    threads: Vec<Option<String>>,
}

/// Writes with [`atomic_write`], but fails or holds the writes a test tells it to.
#[derive(Default)]
pub(crate) struct FakeDisk {
    disk: Mutex<Disk>,
    released: Condvar,
}

impl FakeDisk {
    pub(crate) fn new() -> Arc<FakeDisk> {
        Arc::default()
    }

    /// The function to put into a [`DelayedSave`].
    pub(crate) fn write_fn(self: &Arc<Self>) -> WriteFn {
        let disk = Arc::clone(self);
        Arc::new(move |path, bytes| disk.write(path, bytes))
    }

    fn lock(&self) -> MutexGuard<'_, Disk> {
        self.disk.lock().expect("the fake disk")
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut disk = self.lock();
        disk.begun.push((path.to_path_buf(), bytes.to_vec()));
        disk.threads
            .push(std::thread::current().name().map(str::to_owned));
        disk.active += 1;
        disk.most_active = disk.most_active.max(disk.active);
        let (mut disk, waited) = self
            .released
            .wait_timeout_while(disk, TIMEOUT, |d| d.held)
            .expect("the fake disk");
        disk.active -= 1;
        // A test that forgets to release must fail, not hang.
        if waited.timed_out() {
            return Err(io::Error::other("held for too long"));
        }
        if disk.failures > 0 {
            disk.failures -= 1;
            return Err(io::Error::other("the disk is full (a test)"));
        }
        atomic_write(path, bytes)
    }

    /// The next `n` writes fail.
    pub(crate) fn fail(&self, n: u32) {
        self.lock().failures = n;
    }

    /// Writes that begin from now on wait for [`FakeDisk::release`].
    pub(crate) fn hold(&self) {
        self.lock().held = true;
    }

    /// Lets the held writes go on.
    pub(crate) fn release(&self) {
        self.lock().held = false;
        self.released.notify_all();
    }

    /// The bytes of every write that began, in order.
    pub(crate) fn begun(&self) -> Vec<FileBytes> {
        self.lock().begun.clone()
    }

    /// The most writes there were at the same time.
    pub(crate) fn most_active(&self) -> u32 {
        self.lock().most_active
    }

    /// The names of the threads that wrote, in order.
    pub(crate) fn threads(&self) -> Vec<Option<String>> {
        self.lock().threads.clone()
    }
}
