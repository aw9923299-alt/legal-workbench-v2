use lw_kernel::{BlobStore, Hash, PortError, Redacted, sha256};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Vault {
    pub(crate) root: PathBuf,
}
fn denied() -> io::Error {
    io::ErrorKind::PermissionDenied.into()
}
pub(crate) fn check_dir(dir: &Path) -> io::Result<()> {
    let m = dir.symlink_metadata()?;
    if !m.is_dir() || m.uid() != unsafe { libc::geteuid() } || m.mode() & 0o777 != 0o700 {
        return Err(denied());
    }
    Ok(())
}
pub(crate) fn ensure_dir(dir: &Path) -> io::Result<()> {
    match fs::DirBuilder::new().mode(0o700).create(dir) {
        Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(e),
        _ => check_dir(dir),
    }
}
pub(crate) fn regular(path: &Path) -> io::Result<File> {
    let f = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    if !f.metadata()?.is_file() {
        return Err(denied());
    }
    Ok(f)
}
pub(crate) fn hash_file(path: &Path) -> io::Result<Hash> {
    let mut h = Sha256::new();
    io::copy(&mut regular(path)?, &mut h)?;
    Ok(h.finalize().into())
}
pub(crate) fn verify(path: &Path, id: Hash) -> io::Result<()> {
    let m = path.symlink_metadata()?;
    if !m.is_file() || m.mode() & 0o777 != 0o444 || hash_file(path)? != id {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(())
}
#[cfg(target_os = "macos")]
fn clone_or_copy(source: &Path, temp: &Path) -> io::Result<()> {
    use std::{ffi::CString, os::unix::ffi::OsStrExt};
    // Darwin SDK <sys/clonefile.h> flags absent from libc 0.2.
    const CLONE_NOFOLLOW: u32 = 0x0001;
    const CLONE_NOOWNERCOPY: u32 = 0x0002;
    let src = CString::new(source.as_os_str().as_bytes())?;
    let dst = CString::new(temp.as_os_str().as_bytes())?;
    // Both NUL-terminated buffers live through the call, destination must not exist.
    if unsafe {
        libc::clonefile(
            src.as_ptr(),
            dst.as_ptr(),
            CLONE_NOFOLLOW | CLONE_NOOWNERCOPY,
        )
    } == 0
    {
        return Ok(());
    }
    let e = io::Error::last_os_error();
    if !matches!(e.raw_os_error(), Some(libc::ENOTSUP | libc::EXDEV)) {
        return Err(e);
    }
    copy_exclusive(source, temp)
}
#[cfg(not(target_os = "macos"))]
fn clone_or_copy(source: &Path, temp: &Path) -> io::Result<()> {
    copy_exclusive(source, temp)
}
fn copy_exclusive(source: &Path, temp: &Path) -> io::Result<()> {
    let mut out = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(temp)?;
    io::copy(&mut regular(source)?, &mut out)?;
    Ok(())
}
impl Vault {
    pub fn open(root: &Path) -> io::Result<Self> {
        ensure_dir(root)?;
        for zone in ["cas", "archive", "workspace", "workspace/dropzone"] {
            ensure_dir(&root.join(zone))?
        }
        Ok(Self { root: root.into() })
    }
    pub fn inspect(&self) -> io::Result<()> {
        check_dir(&self.root)?;
        for zone in ["cas", "archive", "workspace", "workspace/dropzone"] {
            check_dir(&self.root.join(zone))?
        }
        Ok(())
    }
    fn publish(
        &self,
        zone: &str,
        id: Hash,
        stage: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        self.publish_as(zone, id, "", stage)
    }
    fn publish_as(
        &self,
        zone: &str,
        id: Hash,
        suffix: &str,
        stage: impl FnOnce(&Path) -> io::Result<()>,
    ) -> io::Result<()> {
        self.inspect()?;
        let dir = self.root.join(zone);
        let dest = dir.join(format!("{}{suffix}", hex::encode(id)));
        let tmp = tempfile::Builder::new()
            .prefix(".incoming-")
            .tempdir_in(&dir)?;
        let staged = tmp.path().join("data");
        stage(&staged)?;
        let file = regular(&staged)?;
        file.set_permissions(fs::Permissions::from_mode(0o444))?;
        file.sync_all()?;
        verify(&staged, id)?;
        // Link only the private staging inode, never the source. link(2) cannot replace a destination.
        match fs::hard_link(&staged, &dest) {
            Ok(()) => {
                fs::remove_file(staged)?;
                File::open(dir)?.sync_all()
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => verify(&dest, id),
            Err(e) => Err(e),
        }
    }
    pub fn import_drop(&self, name: &str) -> io::Result<Hash> {
        self.inspect()?;
        if name.is_empty()
            || name.len() > 240
            || name.starts_with('.')
            || name.contains(['/', '\\', ':'])
            || name.chars().any(char::is_control)
        {
            return Err(denied());
        }
        let src = self.root.join("workspace/dropzone").join(name);
        self.import_selected(&src)
    }
    pub(super) fn import_selected(&self, src: &Path) -> io::Result<Hash> {
        let name = src
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(denied)?;
        if !src.is_absolute()
            || name.starts_with('.')
            || name.len() > 240
            || name.chars().any(char::is_control)
            || src
                .components()
                .any(|p| matches!(p, std::path::Component::ParentDir))
            || src.canonicalize()?.starts_with(self.root.canonicalize()?)
                && !src
                    .canonicalize()?
                    .starts_with(self.root.join("workspace/dropzone").canonicalize()?)
        {
            return Err(denied());
        }
        let src_meta = regular(src)?.metadata()?;
        if src_meta.nlink() != 1 || src_meta.uid() != unsafe { libc::geteuid() } {
            return Err(denied());
        }
        if src_meta.len()
            > (if lw_parser::visual(name) {
                lw_parser::MAX_VISUAL
            } else {
                lw_parser::MAX_FILE
            }) as u64
        {
            return Err(io::ErrorKind::FileTooLarge.into());
        }
        let id = hash_file(src)?;
        self.publish("cas", id, |temp| clone_or_copy(src, temp))?;
        Ok(id)
    }
    pub fn archive_path(&self, id: Hash) -> PathBuf {
        self.root
            .join("archive")
            .join(format!("{}.md", hex::encode(id)))
    }
    pub fn archive_markdown(&self, id: Hash) -> io::Result<()> {
        self.inspect()?;
        let src = self.root.join("cas").join(hex::encode(id));
        verify(&src, id)?;
        self.publish_as("archive", id, ".md", |tmp| clone_or_copy(&src, tmp))
    }
    pub fn archive(&self, id: Hash) -> io::Result<()> {
        self.inspect()?;
        let src = self.root.join("cas").join(hex::encode(id));
        verify(&src, id)?;
        self.publish("archive", id, |temp| clone_or_copy(&src, temp))
    }
}
impl BlobStore for Vault {
    fn put(&self, content: &[u8]) -> Result<Hash, PortError> {
        let id = sha256(content);
        self.publish("cas", id, |temp| {
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(temp)?
                .write_all(content)
        })
        .map_err(|_| PortError::Integrity)?;
        Ok(id)
    }
    fn get(&self, id: Hash) -> Result<Redacted<Vec<u8>>, PortError> {
        use io::Read;
        self.inspect().map_err(|_| PortError::Rejected)?;
        let path = self.root.join("cas").join(hex::encode(id));
        let mut file = regular(&path).map_err(|_| PortError::Unavailable)?;
        if file.metadata().map_err(|_| PortError::Unavailable)?.mode() & 0o777 != 0o444 {
            return Err(PortError::Integrity);
        }
        let mut data = Vec::new();
        Read::by_ref(&mut file)
            .take(lw_parser::MAX_VISUAL as u64 + 1)
            .read_to_end(&mut data)
            .map_err(|_| PortError::Unavailable)?;
        if data.len() > lw_parser::MAX_VISUAL || sha256(&data) != id {
            return Err(PortError::Integrity);
        }
        Ok(Redacted::new(data))
    }
}

impl Vault {
    pub fn read_mail(&self, path: &Path) -> super::Result<lw_parser::intake::Intake> {
        use std::io::Read;
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("eml"))
            || path.canonicalize()?.starts_with(self.root.canonicalize()?)
        {
            return Err(super::Error::Input);
        }
        let fd = regular(path)?;
        let m = fd.metadata()?;
        if m.nlink() != 1 || m.uid() != unsafe { libc::geteuid() } {
            return Err(super::Error::Denied);
        }
        let mut bytes = vec![];
        fd.take(lw_parser::intake::MAX_MAIL as u64 + 1)
            .read_to_end(&mut bytes)?;
        Ok(lw_parser::intake::eml(&bytes)?)
    }
}
