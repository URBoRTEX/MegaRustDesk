//! Portable public account token storage. The file contains a single user-scoped DPAPI blob.

#[cfg(windows)]
pub(super) fn load(id: &str, uuid: &str) -> Result<Option<String>, ()> {
    windows::Store::configured()?.load(id, uuid)
}

#[cfg(windows)]
pub(super) fn save(id: &str, uuid: &str, token: &str) -> Result<(), ()> {
    windows::Store::configured()?.save(id, uuid, token)
}

#[cfg(windows)]
pub(super) fn clear() -> Result<(), ()> {
    windows::Store::configured()?.clear()
}

#[cfg(not(windows))]
pub(super) fn load(_: &str, _: &str) -> Result<Option<String>, ()> {
    Err(())
}

#[cfg(not(windows))]
pub(super) fn save(_: &str, _: &str, _: &str) -> Result<(), ()> {
    Err(())
}

#[cfg(not(windows))]
pub(super) fn clear() -> Result<(), ()> {
    Err(())
}

#[cfg(windows)]
mod windows {
    use std::{
        ffi::{c_void, OsString},
        fs::{self, File, Metadata, OpenOptions},
        io::{ErrorKind, Read, Write},
        os::windows::{
            ffi::OsStrExt,
            fs::{MetadataExt, OpenOptionsExt},
            io::{AsRawHandle, RawHandle},
        },
        path::{Component, PathBuf, Prefix},
        ptr::{self, null, null_mut},
        sync::atomic::{AtomicU64, Ordering},
        time::{SystemTime, UNIX_EPOCH},
    };

    const FILE_NAME: &str = "public-account.dpapi";
    const ENTROPY_NAMESPACE: &[u8] =
        b"MegaRustDesk/public-account/v1\0https://admin.rustdesk.com\0";
    const MAX_IDENTITY_BYTES: usize = 256;
    const MAX_TOKEN_BYTES: usize = 16 * 1024;
    const MAX_BLOB_BYTES: usize = 64 * 1024;

    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_LIST_DIRECTORY: u32 = 1;
    const FILE_READ_ATTRIBUTES: u32 = 0x80;
    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const FILE_SHARE_DELETE: u32 = 4;
    const FILE_STANDARD_INFO_CLASS: i32 = 1;
    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 1;

    pub(super) struct Store {
        path: PathBuf,
        // Keep the checked directories open without sharing delete through the operation.
        _directories: Vec<File>,
    }

    impl Store {
        pub(super) fn configured() -> Result<Self, ()> {
            Self::open(std::env::var_os("RUSTDESK_AGENT_DATA"))
        }

        fn open(configured_data: Option<OsString>) -> Result<Self, ()> {
            let data = PathBuf::from(configured_data.ok_or(())?);
            if !data.is_absolute()
                || !matches!(
                    data.components().next(),
                    Some(Component::Prefix(prefix))
                        if matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_))
                )
                || data.components().any(|component| match component {
                    Component::ParentDir => true,
                    Component::Normal(name) => {
                        let last = name.encode_wide().last();
                        last == Some(u16::from(b'.'))
                            || last == Some(u16::from(b' '))
                            || name.encode_wide().any(|unit| unit == u16::from(b':'))
                    }
                    _ => false,
                })
            {
                return Err(());
            }

            let ancestors: Vec<_> = data.ancestors().collect();
            let mut directories = Vec::with_capacity(ancestors.len());
            for path in ancestors.into_iter().rev() {
                let directory = OpenOptions::new()
                    .access_mode(FILE_LIST_DIRECTORY | FILE_READ_ATTRIBUTES)
                    .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
                    .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
                    .open(path)
                    .map_err(|_| ())?;
                let metadata = directory.metadata().map_err(|_| ())?;
                if !metadata.is_dir() || is_reparse_point(&metadata) {
                    return Err(());
                }
                directories.push(directory);
            }

            Ok(Self {
                path: data.join(FILE_NAME),
                _directories: directories,
            })
        }

        pub(super) fn load(&self, id: &str, uuid: &str) -> Result<Option<String>, ()> {
            let entropy = entropy(id, uuid)?;
            let file = match OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&self.path)
            {
                Ok(file) => file,
                Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
                Err(_) => return Err(()),
            };
            let metadata = file.metadata().map_err(|_| ())?;
            if !metadata.is_file()
                || is_reparse_point(&metadata)
                || metadata.len() > MAX_BLOB_BYTES as u64
                || !has_single_link(&file)
            {
                return Err(());
            }

            let mut encrypted = Vec::new();
            file.take(MAX_BLOB_BYTES as u64 + 1)
                .read_to_end(&mut encrypted)
                .map_err(|_| ())?;
            if encrypted.is_empty() || encrypted.len() > MAX_BLOB_BYTES {
                return Err(());
            }

            let decrypted = transform(&encrypted, &entropy, false)?;
            let token = decrypted.bytes(MAX_TOKEN_BYTES)?;
            if !is_token(token) {
                return Err(());
            }
            Ok(Some(std::str::from_utf8(token).map_err(|_| ())?.to_owned()))
        }

        pub(super) fn save(&self, id: &str, uuid: &str, token: &str) -> Result<(), ()> {
            let entropy = entropy(id, uuid)?;
            if !is_token(token.as_bytes()) {
                return Err(());
            }
            let encrypted = transform(token.as_bytes(), &entropy, true)?;
            let bytes = encrypted.bytes(MAX_BLOB_BYTES)?;
            self.check_destination()?;

            let staging = self
                .path
                .with_file_name(unique_name(".public-account-", ".tmp"));
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .share_mode(0)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
                .open(&staging)
                .map_err(|_| ())?;
            let written = file.write_all(bytes).and_then(|_| file.sync_all());
            drop(file);
            let result = written.and_then(|_| fs::rename(&staging, &self.path));
            if result.is_err() {
                let _ = fs::remove_file(&staging);
            }
            result.map_err(|_| ())
        }

        pub(super) fn clear(&self) -> Result<(), ()> {
            self.check_destination()?;
            match fs::remove_file(&self.path) {
                Ok(()) => Ok(()),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                Err(_) => Err(()),
            }
        }

        fn check_destination(&self) -> Result<(), ()> {
            match fs::symlink_metadata(&self.path) {
                Ok(metadata) if metadata.is_file() && !is_reparse_point(&metadata) => Ok(()),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
                _ => Err(()),
            }
        }
    }

    fn is_reparse_point(metadata: &Metadata) -> bool {
        metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }

    fn entropy(id: &str, uuid: &str) -> Result<Vec<u8>, ()> {
        let mut entropy = Vec::from(ENTROPY_NAMESPACE);
        for value in [id, uuid] {
            if value.is_empty() || value.len() > MAX_IDENTITY_BYTES {
                return Err(());
            }
            entropy.extend_from_slice(&(value.len() as u16).to_le_bytes());
            entropy.extend_from_slice(value.as_bytes());
        }
        Ok(entropy)
    }

    fn is_token(bytes: &[u8]) -> bool {
        !bytes.is_empty()
            && bytes.len() <= MAX_TOKEN_BYTES
            && bytes.iter().all(|byte| byte.is_ascii_graphic())
    }

    fn unique_name(prefix: &str, suffix: &str) -> String {
        static SEQUENCE: AtomicU64 = AtomicU64::new(0);
        let pid = std::process::id();
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let sequence = SEQUENCE.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}{pid}-{time}-{sequence}{suffix}")
    }

    #[repr(C)]
    struct FileStandardInfo {
        allocation_size: i64,
        end_of_file: i64,
        number_of_links: u32,
        delete_pending: u8,
        directory: u8,
    }

    fn has_single_link(file: &File) -> bool {
        let mut info = std::mem::MaybeUninit::<FileStandardInfo>::uninit();
        // The API initializes the struct on success for FileStandardInfo.
        unsafe {
            GetFileInformationByHandleEx(
                file.as_raw_handle(),
                FILE_STANDARD_INFO_CLASS,
                info.as_mut_ptr().cast(),
                std::mem::size_of::<FileStandardInfo>() as u32,
            ) != 0
                && info.assume_init().number_of_links == 1
        }
    }

    #[repr(C)]
    struct Blob {
        size: u32,
        data: *mut u8,
    }

    impl Blob {
        fn input(bytes: &[u8]) -> Self {
            Self {
                size: bytes.len() as u32,
                // The Win32 signature is non-const for these input-only buffers.
                data: bytes.as_ptr() as *mut u8,
            }
        }
    }

    struct LocalBlob {
        blob: Blob,
        plaintext: bool,
    }

    impl LocalBlob {
        fn bytes(&self, max: usize) -> Result<&[u8], ()> {
            let size = self.blob.size as usize;
            if self.blob.data.is_null() || size == 0 || size > max {
                return Err(());
            }
            // Successful DPAPI output owns size readable bytes until LocalFree.
            Ok(unsafe { std::slice::from_raw_parts(self.blob.data, size) })
        }
    }

    impl Drop for LocalBlob {
        fn drop(&mut self) {
            if !self.blob.data.is_null() {
                unsafe {
                    if self.plaintext {
                        for offset in 0..self.blob.size as usize {
                            ptr::write_volatile(self.blob.data.add(offset), 0);
                        }
                    }
                    LocalFree(self.blob.data.cast());
                }
            }
        }
    }

    fn transform(bytes: &[u8], entropy: &[u8], protect: bool) -> Result<LocalBlob, ()> {
        let mut input = Blob::input(bytes);
        let mut entropy = Blob::input(entropy);
        let mut output = LocalBlob {
            blob: Blob {
                size: 0,
                data: null_mut(),
            },
            plaintext: false,
        };
        // DPAPI defaults to the current Windows user. No prompt or machine-wide flag is supplied.
        let ok = unsafe {
            if protect {
                CryptProtectData(
                    &mut input,
                    null(),
                    &mut entropy,
                    null_mut(),
                    null_mut(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output.blob,
                )
            } else {
                CryptUnprotectData(
                    &mut input,
                    null_mut(),
                    &mut entropy,
                    null_mut(),
                    null_mut(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output.blob,
                )
            }
        };
        if ok == 0 {
            return Err(());
        }
        output.plaintext = !protect;
        Ok(output)
    }

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            input: *mut Blob,
            description: *const u16,
            entropy: *mut Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
        fn CryptUnprotectData(
            input: *mut Blob,
            description: *mut *mut u16,
            entropy: *mut Blob,
            reserved: *mut c_void,
            prompt: *mut c_void,
            flags: u32,
            output: *mut Blob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(memory: *mut c_void) -> *mut c_void;
        fn GetFileInformationByHandleEx(
            file: RawHandle,
            class: i32,
            information: *mut c_void,
            size: u32,
        ) -> i32;
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        const ID: &str = "fixture-device";
        const UUID: &str = "Zml4dHVyZS11dWlk";
        const TOKEN: &str = "only.a.synthetic.token";

        struct TestDir(PathBuf);

        impl TestDir {
            fn new() -> Self {
                let path = std::env::current_exe()
                    .unwrap()
                    .parent()
                    .unwrap()
                    .join(unique_name("mega-login-store-", ""));
                fs::create_dir(&path).unwrap();
                Self(path)
            }

            fn open(&self) -> Store {
                Store::open(Some(self.0.clone().into_os_string())).unwrap()
            }
        }

        impl Drop for TestDir {
            fn drop(&mut self) {
                let _ = fs::remove_dir_all(&self.0);
            }
        }

        #[test]
        fn encrypted_identity_bound_file_can_be_reopened_replaced_and_cleared() {
            let dir = TestDir::new();
            let store = dir.open();
            assert_eq!(store.load(ID, UUID), Ok(None));
            store.save(ID, UUID, TOKEN).unwrap();
            let encrypted = fs::read(&store.path).unwrap();
            assert!(!encrypted
                .windows(TOKEN.len())
                .any(|window| window == TOKEN.as_bytes()));
            let viewer = dir.open();
            assert_eq!(viewer.load(ID, UUID).unwrap().as_deref(), Some(TOKEN));
            assert_eq!(viewer.load("different-device", UUID), Err(()));
            assert_eq!(viewer.load(ID, "different-uuid"), Err(()));
            assert_eq!(store.save(ID, UUID, "invalid\r\nheader"), Err(()));
            assert_eq!(fs::read(&store.path).unwrap(), encrypted);

            store.save(ID, UUID, "replacement.token").unwrap();
            assert_eq!(
                viewer.load(ID, UUID).unwrap().as_deref(),
                Some("replacement.token")
            );
            store.clear().unwrap();
            store.clear().unwrap();
            assert_eq!(viewer.load(ID, UUID), Ok(None));
            assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 0);
        }

        #[test]
        fn rejects_malformed_oversized_and_hard_linked_files() {
            let dir = TestDir::new();
            let store = dir.open();
            fs::write(&store.path, b"not encrypted").unwrap();
            assert_eq!(store.load(ID, UUID), Err(()));
            fs::write(&store.path, vec![0; MAX_BLOB_BYTES + 1]).unwrap();
            assert_eq!(store.load(ID, UUID), Err(()));
            store.save(ID, UUID, TOKEN).unwrap();
            fs::hard_link(&store.path, dir.0.join("alias")).unwrap();
            assert_eq!(store.load(ID, UUID), Err(()));
        }

        #[test]
        fn failed_replace_leaves_existing_credential_and_no_staging_file() {
            let dir = TestDir::new();
            let store = dir.open();
            store.save(ID, UUID, TOKEN).unwrap();
            let locked = OpenOptions::new()
                .read(true)
                .share_mode(FILE_SHARE_READ)
                .open(&store.path)
                .unwrap();
            assert_eq!(store.save(ID, UUID, "replacement.token"), Err(()));
            assert_eq!(store.load(ID, UUID).unwrap().as_deref(), Some(TOKEN));
            assert_eq!(fs::read_dir(&dir.0).unwrap().count(), 1);
            drop(locked);
        }

        #[test]
        fn rejects_linked_directories_and_files() {
            use std::os::windows::fs::{symlink_dir, symlink_file};

            let dir = TestDir::new();
            let target = dir.0.join("target");
            let alias = dir.0.join("alias");
            fs::create_dir(&target).unwrap();
            match symlink_dir(&target, &alias) {
                Err(error) if error.raw_os_error() == Some(1314) => {
                    eprintln!("Windows symlink fixture requires developer mode or SeCreateSymbolicLinkPrivilege");
                    return;
                }
                result => result.unwrap(),
            }
            assert!(Store::open(Some(alias.clone().into_os_string())).is_err());
            fs::create_dir(target.join("child")).unwrap();
            assert!(Store::open(Some(alias.join("child").into_os_string())).is_err());

            let target_store = Store::open(Some(target.into_os_string())).unwrap();
            target_store.save(ID, UUID, TOKEN).unwrap();
            let store = dir.open();
            symlink_file(&target_store.path, &store.path).unwrap();
            assert_eq!(store.load(ID, UUID), Err(()));
            assert_eq!(store.save(ID, UUID, "replacement.token"), Err(()));
            assert_eq!(store.clear(), Err(()));
            assert_eq!(target_store.load(ID, UUID).unwrap().as_deref(), Some(TOKEN));
        }

        #[test]
        fn rejects_unconfigured_relative_and_non_file_paths() {
            assert!(Store::open(None).is_err());
            assert!(Store::open(Some("relative".into())).is_err());
            assert!(Store::open(Some("C:\\.. \\escaped".into())).is_err());
            let dir = TestDir::new();
            let store = dir.open();
            fs::create_dir(&store.path).unwrap();
            assert_eq!(store.load(ID, UUID), Err(()));
            assert_eq!(store.save(ID, UUID, TOKEN), Err(()));
            assert_eq!(store.clear(), Err(()));
            assert!(store.path.is_dir());
        }
    }
}
