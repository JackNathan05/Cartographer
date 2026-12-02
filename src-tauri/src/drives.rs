//! Drive list via Win32 (letter, label, type, size, free).

use serde::Serialize;
use std::ptr::null_mut;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW};

#[derive(Serialize, Clone)]
pub struct Drive {
    pub letter: String,
    pub label: String,
    pub kind: &'static str,
    pub fs: String,
    pub total: i64,
    pub free: i64,
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(b: &[u16]) -> String {
    let n = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    String::from_utf16_lossy(&b[..n])
}

/// Asking Windows about every drive takes ~0.6 s here (network / cloud drives answer slowly), and one
/// report can ask several times, so answers are reused for a few seconds.
pub fn list() -> Vec<Drive> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Vec<Drive>)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((t, v)) = c.as_ref() {
            if t.elapsed() < Duration::from_secs(5) {
                return v.clone();
            }
        }
    }
    let v = list_now();
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), v.clone()));
    }
    v
}

fn list_now() -> Vec<Drive> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = char::from(b'A' + i as u8).to_string();
        let root = wide(&format!("{letter}:\\"));
        let kind = match unsafe { GetDriveTypeW(root.as_ptr()) } {
            2 => "removable",
            3 => "fixed",
            4 => "network",
            5 => "cdrom",
            6 => "ramdisk",
            _ => continue,
        };
        let (mut avail, mut total, mut free) = (0u64, 0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(root.as_ptr(), &mut avail, &mut total, &mut free) } == 0 {
            continue; // e.g. empty card reader
        }
        let mut label = [0u16; 261];
        let mut fsname = [0u16; 261];
        unsafe {
            GetVolumeInformationW(
                root.as_ptr(), label.as_mut_ptr(), label.len() as u32, null_mut(), null_mut(), null_mut(),
                fsname.as_mut_ptr(), fsname.len() as u32,
            )
        };
        let label = from_wide(&label);
        let (mut total, mut free) = (total as i64, free as i64);
        // Google Drive for desktop reports the size of the disk its cache lives on, not your Drive storage.
        if label == "Google Drive" {
            if let Some((limit, used)) = google_drive_quota() {
                total = limit;
                free = (limit - used).max(0);
            }
        }
        out.push(Drive { letter, label, kind, fs: from_wide(&fsname), total, free });
    }
    out
}

/// Your Google account storage (limit, used), summed over every account signed in to Drive for desktop.
/// Drive keeps the numbers Google sends it in each account's metadata database (`properties` row
/// `driveway_account`, a protobuf: account.metadata.quota at fields 2.3.1, bytes_limit = 1, used = 3).
/// Read-only; cached for 5 minutes because the drive list itself is asked for every few seconds.
fn google_drive_quota() -> Option<(i64, i64)> {
    use std::sync::Mutex;
    use std::time::{Duration, Instant};
    static CACHE: Mutex<Option<(Instant, Option<(i64, i64)>)>> = Mutex::new(None);
    if let Ok(c) = CACHE.lock() {
        if let Some((t, v)) = c.as_ref() {
            if t.elapsed() < Duration::from_secs(300) {
                return *v;
            }
        }
    }
    let v = read_google_drive_quota();
    if let Ok(mut c) = CACHE.lock() {
        *c = Some((Instant::now(), v));
    }
    v
}

fn read_google_drive_quota() -> Option<(i64, i64)> {
    use rusqlite::{Connection, OpenFlags};
    let root = std::path::PathBuf::from(std::env::var("LOCALAPPDATA").ok()?).join("Google").join("DriveFS");
    let (mut limit, mut used, mut found) = (0i64, 0i64, false);
    for e in std::fs::read_dir(root).ok()?.flatten() {
        let db = e.path().join("metadata_sqlite_db");
        if !db.is_file() {
            continue;
        }
        let Ok(c) = Connection::open_with_flags(&db, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX) else { continue };
        let _ = c.busy_timeout(std::time::Duration::from_millis(500));
        let Ok(blob) = c.query_row("SELECT value FROM properties WHERE property = 'driveway_account'", [], |r| r.get::<_, Vec<u8>>(0)) else { continue };
        let Some(q) = pb_field(&blob, &[2, 3, 1]) else { continue };
        if let (Some(l), Some(u)) = (pb_varint(q, 1), pb_varint(q, 3)) {
            if l > 0 {
                limit += l as i64;
                used += u as i64;
                found = true;
            }
        }
    }
    found.then_some((limit, used))
}

fn pb_read_varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let (mut v, mut s) = (0u64, 0u32);
    loop {
        let x = *b.get(*i)?;
        *i += 1;
        v |= ((x & 0x7f) as u64).checked_shl(s)?;
        if x < 0x80 {
            return Some(v);
        }
        s += 7;
        if s > 63 {
            return None;
        }
    }
}

/// Walk one protobuf message, calling `f(field, wire_type, varint_value, bytes)` for each field.
fn pb_each(b: &[u8], mut f: impl FnMut(u64, u64, u64, &[u8])) -> Option<()> {
    let mut i = 0;
    while i < b.len() {
        let k = pb_read_varint(b, &mut i)?;
        match k & 7 {
            0 => { let v = pb_read_varint(b, &mut i)?; f(k >> 3, 0, v, &[]); }
            1 => i += 8,
            2 => {
                let n = pb_read_varint(b, &mut i)? as usize;
                let s = b.get(i..i.checked_add(n)?)?;
                i += n;
                f(k >> 3, 2, 0, s);
            }
            5 => i += 4,
            _ => return None,
        }
    }
    Some(())
}

/// The nested message at a path of field numbers.
fn pb_field<'a>(b: &'a [u8], path: &[u64]) -> Option<&'a [u8]> {
    let mut cur = b;
    for &want in path {
        let mut next = None;
        let start = cur.as_ptr() as usize;
        pb_each(cur, |f, t, _, s| if f == want && t == 2 && next.is_none() { next = Some((s.as_ptr() as usize - start, s.len())) })?;
        let (off, len) = next?;
        cur = &cur[off..off + len];
    }
    Some(cur)
}

fn pb_varint(b: &[u8], want: u64) -> Option<u64> {
    let mut out = None;
    pb_each(b, |f, t, v, _| if f == want && t == 0 && out.is_none() { out = Some(v) })?;
    out
}

/// Used bytes on the drive that `root` (e.g. "C:\\") lives on.
pub fn used(root: &str) -> Option<i64> {
    let l = root.chars().next()?.to_ascii_uppercase().to_string();
    list().into_iter().find(|d| d.letter == l).map(|d| d.total - d.free)
}
