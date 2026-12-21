use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use tempfile::{Builder, NamedTempFile};

pub(crate) const MAX_CONFIG_BYTES: usize = 16 * 1024;

fn plain(info: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if info.file_attributes() & REPARSE_POINT != 0 {
            return false;
        }
    }
    !info.is_symlink()
}

fn directory_if_present(dir: &Path) -> Result<()> {
    match dir.symlink_metadata() {
        Ok(info) => ensure!(
            plain(&info) && info.is_dir(),
            "expected local directory: {}",
            dir.display()
        ),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

pub(crate) fn managed_dir(child: &str) -> Result<PathBuf> {
    let home = crate::dirs_home().context("An absolute HOME or USERPROFILE is required")?;
    managed_dir_in(&home, child)
}

fn managed_dir_in(home: &Path, child: &str) -> Result<PathBuf> {
    ensure!(home.is_absolute(), "Expected an absolute home directory");
    let dir = home.join(".ownterm");
    directory_if_present(&dir)?;
    if child.is_empty() {
        return Ok(dir);
    }
    ensure!(
        Path::new(child).file_name() == Some(child.as_ref()),
        "Invalid storage directory"
    );
    let nested = dir.join(child);
    directory_if_present(&nested)?;
    Ok(nested)
}

pub(crate) fn read_limited(path: &Path, limit: usize) -> Result<Option<Vec<u8>>> {
    let info = match path.symlink_metadata() {
        Ok(info) => info,
        Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    ensure!(plain(&info) && info.is_file(), "Expected a regular file");
    ensure!(info.len() <= limit as u64, "File exceeds {limit} bytes");
    let file = File::open(path)?;
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "File exceeds {limit} bytes");
    Ok(Some(bytes))
}

pub(crate) fn read_config(path: &Path) -> Result<Option<String>> {
    Ok(read_limited(path, MAX_CONFIG_BYTES)?
        .map(String::from_utf8)
        .transpose()?)
}

pub(crate) fn remove_locked(path: &Path) -> Result<()> {
    check_destination(path)?;
    match fs::remove_file(path) {
        Ok(()) => {
            #[cfg(unix)]
            File::open(path.parent().context("Missing parent")?)?.sync_all()?;
            Ok(())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err.into()),
    }
}

pub(crate) fn check_destination(path: &Path) -> Result<()> {
    match path.symlink_metadata() {
        Ok(info) => ensure!(
            plain(&info) && info.is_file(),
            "not a regular file: {}",
            path.display()
        ),
        Err(err) if err.kind() == io::ErrorKind::NotFound => {}
        Err(err) => return Err(err.into()),
    }
    Ok(())
}

pub(crate) fn lock_directory(dir: &Path) -> Result<File> {
    create_dir(dir)?;
    let path = dir.join(".ownterm.lock");
    check_destination(&path)?;
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)?;
    lock.lock()?;
    Ok(lock)
}

fn create_dir(dir: &Path) -> Result<()> {
    directory_if_present(dir)?;
    let mut builder = fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.recursive(true).create(dir)?;
    let info = dir.symlink_metadata()?;
    ensure!(
        plain(&info) && info.is_dir(),
        "expected directory: {}",
        dir.display()
    );
    Ok(())
}

pub(crate) fn private_tempfile(parent: &Path) -> io::Result<NamedTempFile> {
    #[cfg(windows)]
    return Builder::new().make_in(parent, windows_private_file);
    #[cfg(not(windows))]
    Builder::new().tempfile_in(parent)
}

#[cfg(windows)]
fn windows_private_file(path: &Path) -> io::Result<File> {
    use std::os::windows::{ffi::OsStrExt, io::FromRawHandle};
    use std::ptr::null_mut;
    use windows_sys::Win32::{
        Foundation::{GENERIC_WRITE, INVALID_HANDLE_VALUE, LocalFree},
        Security::{
            Authorization::{
                ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
            },
            SECURITY_ATTRIBUTES,
        },
        Storage::FileSystem::{
            CREATE_NEW, CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_DELETE, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        },
    };

    let path: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    if path[..path.len() - 1].contains(&0) {
        return Err(io::Error::from(io::ErrorKind::InvalidInput));
    }
    let mut descriptor = null_mut();
    // Protect the DACL from inherited grants before the first byte can be written.
    // SAFETY: the UTF-16 inputs are terminated. CreateFileW copies the descriptor and the file
    // takes ownership of the successful handle. The descriptor must be released with LocalFree.
    unsafe {
        if ConvertStringSecurityDescriptorToSecurityDescriptorW(
            windows_sys::core::w!("D:P(A;;FA;;;OW)"),
            SDDL_REVISION_1,
            &mut descriptor,
            null_mut(),
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        let attributes = SECURITY_ATTRIBUTES {
            nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: descriptor,
            bInheritHandle: 0,
        };
        let handle = CreateFileW(
            path.as_ptr(),
            GENERIC_WRITE,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            &attributes,
            CREATE_NEW,
            FILE_ATTRIBUTE_NORMAL,
            null_mut(),
        );
        let result = if handle == INVALID_HANDLE_VALUE {
            Err(io::Error::last_os_error())
        } else {
            Ok(File::from_raw_handle(handle))
        };
        LocalFree(descriptor);
        result
    }
}

pub(crate) fn replace(path: &Path, write: impl FnOnce(&mut File) -> Result<()>) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    create_dir(parent)?;
    replace_in(parent, path, write)
}

/// Atomically export into an existing directory with owner-only permissions.
pub fn write_private_export(path: &Path, contents: &[u8]) -> io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    if !parent.metadata()?.is_dir() {
        return Err(io::ErrorKind::NotADirectory.into());
    }
    replace_in(parent, path, |file| Ok(file.write_all(contents)?)).map_err(|error| {
        let kind = error
            .downcast_ref::<io::Error>()
            .map_or(io::ErrorKind::Other, io::Error::kind);
        io::Error::new(kind, error)
    })
}

fn replace_in(
    parent: &Path,
    path: &Path,
    write: impl FnOnce(&mut File) -> Result<()>,
) -> Result<()> {
    check_destination(path)?;
    let mut tmp = private_tempfile(parent)?;
    write(tmp.as_file_mut())?;
    tmp.as_file_mut().flush()?;
    tmp.as_file().sync_all()?;
    tmp.persist(path)
        .with_context(|| format!("failed to replace {}", path.display()))?;
    #[cfg(unix)]
    File::open(parent)?.sync_all()?;
    Ok(())
}

#[cfg(test)]
#[path = "private_file_tests.rs"]
mod tests;
