//! Ownership boundary for file descriptors transferred from the Android host.
//!
//! Kotlin obtains a fresh descriptor from ContentResolver and transfers its
//! ownership with ParcelFileDescriptor.detachFd(). The JNI adapter must call
//! this function exactly once for each successfully detached descriptor.
//! The returned File owns the descriptor and closes it on drop. It must never
//! be wrapped again or closed separately by the caller.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};

const READ_POLL_INTERVAL_MS: i32 = 50;

/// Adopts a descriptor whose ownership has been transferred to Rust.
///
/// # Safety
///
/// raw_fd must be a valid, open descriptor that the caller exclusively owns
/// and will not close or use after this call. Ownership is transferred even
/// when the returned File is subsequently dropped. The descriptor must refer
/// to an object suitable for the requested operation; seekability is checked
/// by the hashing layer and is not assumed here.
pub unsafe fn take_owned_file_descriptor(raw_fd: RawFd) -> io::Result<File> {
    if raw_fd < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "file descriptor must be non-negative",
        ));
    }

    // SAFETY: upheld by the caller contract above.
    let owned = unsafe { OwnedFd::from_raw_fd(raw_fd) };
    Ok(File::from(owned))
}

/// A descriptor-backed reader that checks native-session cancellation while
/// waiting for data. Regular files are immediately readable; pipe-backed
/// ContentResolver descriptors are polled in short intervals so a blocked
/// read does not indefinitely delay cooperative cancellation.
///
/// If a descriptor cannot be polled, the read fails and the caller can retain
/// the Kotlin fallback instead of risking an uninterruptible blocking read.
pub struct CancellableFile<C> {
    file: File,
    is_cancelled: C,
}

impl<C> CancellableFile<C> {
    pub fn new(file: File, is_cancelled: C) -> Self {
        Self { file, is_cancelled }
    }
}

impl<C> Read for CancellableFile<C>
where
    C: FnMut() -> bool,
{
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }

        loop {
            if (self.is_cancelled)() {
                // The hashing layer checks cancellation immediately after
                // every read, so this sentinel becomes HashError::Cancelled.
                return Ok(0);
            }

            let mut descriptor = libc::pollfd {
                fd: self.file.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: descriptor points to one initialized pollfd for the
            // duration of the call; poll does not retain the pointer.
            let ready = unsafe { libc::poll(&mut descriptor, 1, READ_POLL_INTERVAL_MS) };

            if ready == 0 {
                continue;
            }
            if ready < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }

            if descriptor.revents & libc::POLLNVAL != 0 {
                return Err(io::Error::from_raw_os_error(libc::EBADF));
            }

            if descriptor.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
                if (self.is_cancelled)() {
                    return Ok(0);
                }
                return self.file.read(buffer);
            }
        }
    }
}

impl<C> Seek for CancellableFile<C> {
    fn seek(&mut self, position: SeekFrom) -> io::Result<u64> {
        self.file.seek(position)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::fd::IntoRawFd;
    use std::os::unix::net::UnixStream;
    use std::sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc,
    };
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn rejects_negative_descriptor_without_adopting_it() {
        // SAFETY: a negative descriptor is rejected before ownership is taken.
        let error = unsafe { take_owned_file_descriptor(-1) }.unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn adopted_descriptor_is_readable_and_owned_by_file() {
        let original = File::open("/dev/null").expect("open null device");
        let raw_fd = original.into_raw_fd();

        // SAFETY: into_raw_fd transferred exclusive ownership to this test.
        let mut adopted = unsafe { take_owned_file_descriptor(raw_fd) }.unwrap();
        let mut byte = [0u8; 1];
        assert_eq!(adopted.read(&mut byte).unwrap(), 0);
    }

    #[test]
    fn reads_available_pipe_data_and_reports_eof() {
        use std::io::Write;

        let (reader, mut writer) = UnixStream::pair().expect("create test stream");
        let raw_fd = reader.into_raw_fd();
        // SAFETY: into_raw_fd transferred exclusive ownership to this test.
        let file = unsafe { take_owned_file_descriptor(raw_fd) }.unwrap();

        writer.write_all(b"rust").expect("write test payload");
        drop(writer);

        let mut reader = CancellableFile::new(file, || false);
        let mut buffer = [0u8; 8];
        let count = reader.read(&mut buffer).expect("read available payload");
        assert_eq!(&buffer[..count], b"rust");
        assert_eq!(reader.read(&mut buffer).expect("read pipe EOF"), 0);
    }

    #[test]
    fn cancellation_interrupts_a_blocked_stream_read_without_closing_the_peer() {
        let (reader, _writer) = UnixStream::pair().expect("create test stream");
        let raw_fd = reader.into_raw_fd();
        // SAFETY: into_raw_fd transferred exclusive ownership to this test.
        let file = unsafe { take_owned_file_descriptor(raw_fd) }.unwrap();

        let cancelled = Arc::new(AtomicBool::new(false));
        let worker_cancelled = Arc::clone(&cancelled);
        let (started_tx, started_rx) = mpsc::channel();

        let worker = thread::spawn(move || {
            let mut reader =
                CancellableFile::new(file, move || worker_cancelled.load(Ordering::Acquire));
            started_tx.send(()).unwrap();
            let mut byte = [0u8; 1];
            reader.read(&mut byte).unwrap()
        });

        started_rx
            .recv_timeout(Duration::from_secs(1))
            .expect("reader worker did not start");
        // Keep the peer open and send no data: a plain blocking read would
        // remain blocked. Allow the worker to enter poll before cancelling.
        thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        cancelled.store(true, Ordering::Release);

        let count = worker.join().expect("reader worker panicked");
        assert_eq!(count, 0);
        assert!(started.elapsed() < Duration::from_secs(1));
    }
}
