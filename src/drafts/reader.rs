//! A shared Windows content handle avoids reopening an actively written log
//! twice per generation. Revalidate through attributes-only handles at the
//! path, never by assuming a file with the same name is the original file.
use std::fs::File;
use std::io;
use std::path::Path;

/// Exactly one entry per HUD instance, dropped with the instance. No
/// cached bytes, offsets, runner assignments or counters cross requests.
#[derive(Default)]
pub(crate) struct ReaderCache {
    #[cfg(windows)]
    current: std::sync::Mutex<Option<std::sync::Arc<windows::Shared>>>,
}

impl ReaderCache {
    /// Release the last reader before a private engine's directory is
    /// removed. Background telemetry may still hold another AppState Arc.
    pub(crate) fn clear(&self) {
        #[cfg(windows)]
        {
            *self.current.lock().expect("draft reader cache") = None;
        }
    }
}

#[derive(Default)]
pub(super) struct Reader {
    #[cfg(windows)]
    shared: Option<std::sync::Arc<windows::Shared>>,
}

impl Reader {
    pub(super) fn acquire(path: &Path, cache: Option<&ReaderCache>) -> io::Result<Self> {
        // Only the Windows HTTP path benefits from a persistent handle.
        // Unsupported filesystems, CLI-only captures and Unix use fresh
        // opens with the original file-key and byte-anchor checks.
        #[cfg(windows)]
        if let Some(cache) = cache
            && let Ok(id) = windows::path_identity(path)
        {
            let mut current = cache.current.lock().expect("draft reader cache");
            if current.as_ref().is_none_or(|r| r.id != id) {
                let file = File::open(path)?;
                if windows::identity(&file)? != id {
                    return Err(io::Error::other("Log changed during open"));
                }
                *current = Some(std::sync::Arc::new(windows::Shared {
                    id,
                    file: std::sync::Mutex::new(file),
                }));
            }
            return Ok(Self {
                shared: current.clone(),
            });
        }
        #[cfg(not(windows))]
        let _ = (path, cache);
        Ok(Self::default())
    }

    pub(super) fn current(&self, path: &Path) -> io::Result<bool> {
        #[cfg(windows)]
        if let Some(reader) = &self.shared {
            return Ok(windows::path_identity(path)? == reader.id);
        }
        #[cfg(not(windows))]
        let _ = path;
        Ok(true)
    }

    /// The guard covers one seek/read pair only. No lock is held during
    /// generation or while parsing the newly captured bytes.
    pub(super) fn read<T>(
        &self,
        path: &Path,
        observe: impl FnOnce(&mut File) -> io::Result<T>,
    ) -> io::Result<T> {
        #[cfg(windows)]
        if let Some(reader) = &self.shared {
            return observe(&mut reader.file.lock().expect("draft reader"));
        }
        observe(&mut File::open(path)?)
    }
}

#[cfg(windows)]
mod windows {
    use super::*;
    use std::mem::MaybeUninit;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ID_INFO, FILE_READ_ATTRIBUTES, FileIdInfo, GetFileInformationByHandleEx,
    };

    pub(super) struct Shared {
        pub(super) id: (u64, [u8; 16]),
        pub(super) file: std::sync::Mutex<File>,
    }

    pub(super) fn identity(file: &File) -> io::Result<(u64, [u8; 16])> {
        let mut info = MaybeUninit::<FILE_ID_INFO>::uninit();
        // SAFETY: file remains open for the call. The output buffer is
        // sized and aligned for FileIdInfo, and read only on success.
        let info = unsafe {
            if GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FileIdInfo,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<FILE_ID_INFO>() as u32,
            ) == 0
            {
                return Err(io::Error::last_os_error());
            }
            info.assume_init()
        };
        if info.FileId.Identifier == [0; 16] {
            return Err(io::Error::other("No stable log file identity"));
        }
        Ok((info.VolumeSerialNumber, info.FileId.Identifier))
    }

    pub(super) fn path_identity(path: &Path) -> io::Result<(u64, [u8; 16])> {
        // Rust's default Windows share flags include READ, WRITE and DELETE,
        // so neither the stream nor this probe denies rotation by the writer.
        let file = File::options()
            .access_mode(FILE_READ_ATTRIBUTES)
            .open(path)?;
        identity(&file)
    }
}
