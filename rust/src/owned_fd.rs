//! Ownership boundary for file descriptors transferred from the Android host.
//!
//! Kotlin obtains a fresh descriptor from ContentResolver and transfers its
//! ownership with ParcelFileDescriptor.detachFd(). The JNI adapter must call
//! this function exactly once for each successfully detached descriptor.
//! The returned File owns the descriptor and closes it on drop. It must never
//! be wrapped again or closed separately by the caller.

use std::fs::File;
use std::io;
use std::os::fd::{FromRawFd, OwnedFd, RawFd};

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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::fd::IntoRawFd;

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
}
