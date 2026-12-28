//! Manual hand-off to one owner-enrolled, hash-pinned local RDP adapter.
//! This feature never receives a command, address or path from a peer, the
//! portable directory, a URL or the UI. No session or input is exposed to MCP.
use sha2::{Digest, Sha256};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io::{ErrorKind, Read},
    os::windows::process::CommandExt,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Component, Path, PathBuf, Prefix},
    process::{Command, Stdio},
    ptr::null_mut,
};
use winapi::um::{fileapi::GetFileInformationByHandle, fileapi::BY_HANDLE_FILE_INFORMATION};
use winreg::{
    enums::{HKEY_CURRENT_USER, KEY_READ, REG_SZ},
    RegKey,
};

const SETTINGS: &str = r"Software\MegaRustDesk\PairedDesktop";
const MAX_ADAPTER_SIZE: u64 = 8 * 1024 * 1024;
const ADAPTER: &str = "PairedDesktop.exe";
const REPARSE: u32 = 0x400;
const INSPECT_LINK: u32 = 0x0020_0000;
const DIRECTORY: u32 = 0x0200_0000;
const SHARE_READ: u32 = 1;
const SHARE_WRITE: u32 = 2;
const READ_ATTRIBUTES: u32 = 0x80;

#[link(name = "shell32")]
extern "system" {
    fn SHGetFolderPathW(
        hwnd: *mut std::ffi::c_void,
        folder: i32,
        token: *mut std::ffi::c_void,
        flags: u32,
        path: *mut u16,
    ) -> i32;
    fn IsUserAnAdmin() -> i32;
}
#[link(name = "kernel32")]
extern "system" {
    fn GetDriveTypeW(root: *const u16) -> u32;
}

struct Binding<'a> {
    id: &'a str,
    sha: &'a str,
}

fn numeric(id: &str) -> bool {
    (7..=12).contains(&id.len()) && !id.starts_with('0') && id.bytes().all(|n| n.is_ascii_digit())
}

fn parse(raw: &str) -> Result<Binding<'_>, ()> {
    let parts: Vec<_> = raw.split('|').collect();
    let ["v1", id, sha] = parts.as_slice() else {
        return Err(());
    };
    if !numeric(id) || sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(());
    }
    Ok(Binding { id, sha })
}

// The launcher is an explicit setting of the current Windows user. It is
// deliberately absent from the portable configuration and release archive.
fn registration() -> Result<Option<String>, ()> {
    let key = match RegKey::predef(HKEY_CURRENT_USER).open_subkey_with_flags(SETTINGS, KEY_READ) {
        Ok(key) => key,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    let raw = match key.get_raw_value("Binding") {
        Ok(value) => value,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(()),
    };
    if raw.vtype != REG_SZ || raw.bytes.len() > 1024 || raw.bytes.len() % 2 != 0 {
        return Err(());
    }
    let mut text: Vec<u16> = raw
        .bytes
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    if text.pop() != Some(0) || text.contains(&0) {
        return Err(());
    }
    String::from_utf16(&text).map(Some).map_err(|_| ())
}

fn wide(value: &OsStr) -> Vec<u16> {
    value.encode_wide().chain(Some(0)).collect()
}

fn adapter_directory() -> Result<PathBuf, ()> {
    let mut buffer = [0u16; 260];
    // CSIDL_LOCAL_APPDATA, current user, no create or environment lookup.
    if unsafe { SHGetFolderPathW(null_mut(), 0x1c, null_mut(), 0, buffer.as_mut_ptr()) } != 0 {
        return Err(());
    }
    let n = buffer.iter().position(|u| *u == 0).ok_or(())?;
    Ok(PathBuf::from(OsString::from_wide(&buffer[..n]))
        .join("MegaRustDesk")
        .join("PairedDesktop"))
}

fn checked_adapter(dir: &Path, binding: &Binding, launch: impl FnOnce(&Path) -> bool) -> bool {
    // Refuse remote/redirected targets. Hold the parent directories against
    // replacement and the adapter against writes through process creation.
    if !dir.is_absolute()
        || !matches!(dir.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(),Prefix::Disk(_)))
    {
        return false;
    }
    let ancestors: Vec<_> = dir.ancestors().collect();
    let root = wide(ancestors.last().unwrap().as_os_str());
    if unsafe { GetDriveTypeW(root.as_ptr()) } != 3 {
        return false;
    }
    let mut guards = Vec::new();
    for parent in ancestors.into_iter().rev() {
        let Ok(handle) = OpenOptions::new()
            .access_mode(READ_ATTRIBUTES)
            .share_mode(SHARE_READ | SHARE_WRITE)
            .custom_flags(DIRECTORY | INSPECT_LINK)
            .open(parent)
        else {
            return false;
        };
        if !matches!(handle.metadata(),Ok(m) if m.is_dir() && m.file_attributes() & REPARSE==0) {
            return false;
        }
        guards.push(handle);
    }
    let Ok(files) = std::fs::read_dir(dir) else {
        return false;
    };
    if files
        .map(|f| f.ok().map(|x| x.file_name()))
        .collect::<Vec<_>>()
        != [Some(OsString::from(ADAPTER))]
    {
        return false;
    }
    let path = dir.join(ADAPTER);
    let Ok(handle) = OpenOptions::new()
        .read(true)
        .share_mode(SHARE_READ)
        .custom_flags(INSPECT_LINK)
        .open(&path)
    else {
        return false;
    };
    if !same_adapter(&handle, binding.sha) {
        return false;
    }
    launch(&path)
}

fn same_adapter(handle: &File, sha: &str) -> bool {
    if !matches!(handle.metadata(),Ok(m) if m.is_file() && m.file_attributes() & REPARSE==0
        && (76..=MAX_ADAPTER_SIZE).contains(&m.len()))
    {
        return false;
    }
    let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    if unsafe { GetFileInformationByHandle(handle.as_raw_handle() as _, &mut info) } == 0
        || info.nNumberOfLinks != 1
    {
        return false;
    }
    let mut bytes = Vec::new();
    if handle
        .take(MAX_ADAPTER_SIZE + 1)
        .read_to_end(&mut bytes)
        .is_err()
    {
        return false;
    }
    bytes.starts_with(b"MZ") && format!("{:x}", Sha256::digest(&bytes)).eq_ignore_ascii_case(sha)
}

fn start_adapter(path: &Path) -> bool {
    // The adapter gets no ID, arguments, portable data directory or shell.
    // The application-owned job must not end the owner's independent RDP.
    let mut command = Command::new(path);
    command
        .current_dir(path.parent().unwrap())
        .env_remove("RUSTDESK_AGENT_DATA")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(crate::agent::process_job::spawn_flags());
    command
        .spawn()
        .is_ok_and(|child| crate::agent::process_job::check_child(&child).is_ok())
}

pub fn available() -> bool {
    matches!(registration(), Ok(Some(ref raw)) if parse(raw).is_ok())
}

fn dispatch(
    id: &str,
    profile: Result<Option<String>, ()>,
    launch: impl FnOnce(&Binding) -> bool,
) -> &'static str {
    let direct = id.is_empty();
    if !direct && !numeric(id) {
        return "unmatched";
    }
    let raw = match profile {
        Ok(Some(raw)) => raw,
        Ok(None) if !direct => return "unmatched",
        _ => return "blocked",
    };
    if !direct && raw.split('|').nth(1) != Some(id) {
        return "unmatched";
    }
    let Ok(binding) = parse(&raw) else {
        return "blocked";
    };
    if !direct && id != binding.id {
        return "unmatched";
    }
    if launch(&binding) {
        "opened"
    } else {
        "blocked"
    }
}

pub fn open(id: &str) -> &'static str {
    dispatch(id, registration(), |entry| {
        if unsafe { IsUserAnAdmin() } != 0 {
            return false;
        }
        adapter_directory().is_ok_and(|dir| checked_adapter(&dir, entry, start_adapter))
    })
}

#[cfg(paired_desktop_standalone)]
include!("../../tools/agent/test_paired_desktop.rs");
