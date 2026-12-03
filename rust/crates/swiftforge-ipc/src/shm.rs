//! Shared memory for frames (ADR 0010, phase 3b).
//!
//! Copying a 1280×800 RGBA frame through a pipe moves ~4 MB per paint. The
//! renderer creates a POSIX shared-memory object, announces its name, and then
//! writes pixels straight into it; only the notice and the glyph runs travel
//! over the pipe.
//!
//! The creator unlinks the object when it is dropped, so the region cannot
//! outlive the renderer even if the browser dies first.

use std::ffi::CString;
use std::io;
use std::os::raw::c_void;
use std::ptr;

/// A mapped shared-memory object.
pub struct SharedRegion {
    name: CString,
    ptr: *mut u8,
    len: usize,
    /// Whether this handle created the object (and so must unlink it).
    owner: bool,
    /// Whether the mapping is writable (only the creator's is).
    writable: bool,
}

impl SharedRegion {
    /// Create and map a region of `len` bytes called `name`.
    pub fn create(name: &str, len: usize) -> io::Result<Self> {
        let cname = CString::new(name)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "region name has a NUL"))?;
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty region"));
        }
        // SAFETY: `cname` is a valid C string for the duration of the call.
        let fd = unsafe {
            libc::shm_open(
                cname.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                0o600,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        if unsafe { libc::ftruncate(fd, len as libc::off_t) } != 0 {
            let err = io::Error::last_os_error();
            unsafe {
                libc::close(fd);
                libc::shm_unlink(cname.as_ptr());
            }
            return Err(err);
        }
        let mapped = map(fd, len, true);
        unsafe { libc::close(fd) };
        match mapped {
            Ok(ptr) => Ok(SharedRegion {
                name: cname,
                ptr,
                len,
                owner: true,
                writable: true,
            }),
            Err(err) => {
                unsafe { libc::shm_unlink(cname.as_ptr()) };
                Err(err)
            }
        }
    }

    /// Map an existing region called `name` read-only.
    ///
    /// The reader never writes a frame it was given, and a read-only mapping
    /// means a bug on this side cannot corrupt the renderer's buffer. The object
    /// must already be at least `len` bytes: mapping past its end would raise
    /// SIGBUS on first touch, so a short object is rejected here instead.
    pub fn open(name: &str, len: usize) -> io::Result<Self> {
        let cname = CString::new(name)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "region name has a NUL"))?;
        if len == 0 {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "empty region"));
        }
        // SAFETY: `cname` is a valid C string for the duration of the call.
        let fd = unsafe { libc::shm_open(cname.as_ptr(), libc::O_RDONLY, 0o600) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let size = region_size(fd);
        let mapped = match size {
            Ok(size) if size >= len as libc::off_t => map(fd, len, false),
            Ok(size) => Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("region is {size} bytes, {len} expected"),
            )),
            Err(err) => Err(err),
        };
        unsafe { libc::close(fd) };
        Ok(SharedRegion {
            name: cname,
            ptr: mapped?,
            len,
            owner: false,
            writable: false,
        })
    }

    /// Whether writes through this handle are possible.
    pub fn is_writable(&self) -> bool {
        self.writable
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: `ptr` is a mapping of `len` bytes owned by this struct.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }

    pub fn as_mut_slice(&mut self) -> &mut [u8] {
        assert!(self.writable, "region was opened read-only");
        // SAFETY: as above; `&mut self` makes the exclusive borrow explicit.
        unsafe { std::slice::from_raw_parts_mut(self.ptr, self.len) }
    }
}

fn region_size(fd: libc::c_int) -> io::Result<libc::off_t> {
    // SAFETY: `fd` is an open descriptor and `stat` is a plain output struct.
    let mut stat: libc::stat = unsafe { std::mem::zeroed() };
    if unsafe { libc::fstat(fd, &mut stat) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(stat.st_size)
}

fn map(fd: libc::c_int, len: usize, writable: bool) -> io::Result<*mut u8> {
    let prot = if writable {
        libc::PROT_READ | libc::PROT_WRITE
    } else {
        libc::PROT_READ
    };
    // SAFETY: `fd` is an open shared-memory descriptor of at least `len` bytes.
    let ptr = unsafe {
        libc::mmap(ptr::null_mut(), len, prot, libc::MAP_SHARED, fd, 0)
    };
    if ptr == libc::MAP_FAILED {
        return Err(io::Error::last_os_error());
    }
    Ok(ptr as *mut u8)
}

impl Drop for SharedRegion {
    fn drop(&mut self) {
        // SAFETY: this struct owns the mapping and, when `owner`, the name.
        unsafe {
            libc::munmap(self.ptr as *mut c_void, self.len);
            if self.owner {
                libc::shm_unlink(self.name.as_ptr());
            }
        }
    }
}

/// A name no other renderer will pick: process id plus a caller-chosen tag.
pub fn unique_name(tag: &str) -> String {
    format!("/swiftforge-{}-{tag}", std::process::id())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn create_then_open_sees_the_same_bytes() {
        let name = unique_name("unit-test");
        let mut owner = SharedRegion::create(&name, 16).expect("create");
        owner.as_mut_slice()[..4].copy_from_slice(&[1, 2, 3, 4]);

        let reader = SharedRegion::open(&name, 16).expect("open");
        assert_eq!(&reader.as_slice()[..4], &[1, 2, 3, 4]);
        assert_eq!(reader.len(), 16);
    }

    #[test]
    fn a_region_that_is_too_small_does_not_open() {
        // POSIX shared memory is page-granular on Darwin (a 16-byte request
        // reports 16 KiB), so a genuinely short object has to be made directly.
        let name = unique_name("too-small");
        let cname = CString::new(name.as_str()).expect("name");
        // SAFETY: `cname` is a valid C string and the descriptor is closed below.
        let fd = unsafe {
            libc::shm_open(
                cname.as_ptr(),
                libc::O_CREAT | libc::O_EXCL | libc::O_RDWR,
                0o600,
            )
        };
        assert!(fd >= 0, "shm_open: {}", io::Error::last_os_error());
        assert_eq!(unsafe { libc::ftruncate(fd, 0) }, 0);
        unsafe { libc::close(fd) };

        let err = match SharedRegion::open(&name, 16) {
            Ok(_) => panic!("a zero-length object must not map"),
            Err(err) => err,
        };
        assert_eq!(err.kind(), io::ErrorKind::InvalidData, "{err}");
        unsafe { libc::shm_unlink(cname.as_ptr()) };
    }

    #[test]
    fn only_the_creator_can_write() {
        let name = unique_name("write-check");
        let owner = SharedRegion::create(&name, 4096).expect("create");
        assert!(owner.is_writable());
        let reader = SharedRegion::open(&name, 4096).expect("open");
        assert!(!reader.is_writable());
    }

    #[test]
    fn an_unknown_region_does_not_open() {
        assert!(SharedRegion::open(&unique_name("missing"), 16).is_err());
    }

    #[test]
    fn zero_length_is_rejected() {
        assert!(SharedRegion::create(&unique_name("empty"), 0).is_err());
    }
}
