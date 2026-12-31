#![forbid(unsafe_code)]

use std::fs::{File, OpenOptions};
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

pub(crate) const BINARY_CHECK_LIMIT: usize = 256 * 1024;
pub(crate) const FIRST_READ_PROBE: usize = 8 * 1024;
pub(crate) const LINE_BUF_SIZE: usize = 256 * 1024;
pub(crate) const LARGE_FILE_THRESHOLD: u64 = 4 * 1024 * 1024;
pub(crate) const CHUNK_SIZE: u64 = 2 * 1024 * 1024;

#[cfg(target_vendor = "apple")]
pub(crate) const SF_DATALESS: u32 = 0x4000_0000;

#[inline]
pub(crate) fn count_newlines(bytes: &[u8]) -> u64 {
    let mut total = 0u64;
    let (chunks, remainder) = bytes.as_chunks::<240>();
    for chunk in chunks {
        let mut count = 0u8;
        for &byte in chunk {
            count += u8::from(byte == b'\n');
        }
        total += u64::from(count);
    }
    for &byte in remainder {
        total += u64::from(byte == b'\n');
    }
    total
}

#[inline]
fn read_retry(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    loop {
        match file.read(buf) {
            Ok(n) => return Ok(n),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

#[cfg(unix)]
#[inline]
fn read_at_retry(file: &File, buf: &mut [u8], offset: u64) -> io::Result<usize> {
    use std::os::unix::fs::FileExt;
    loop {
        match file.read_at(buf, offset) {
            Ok(n) => return Ok(n),
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
}

pub(crate) fn open_regular_nofollow(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts.open(path)
}

pub(crate) fn open_regular_follow(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK);
    }
    opts.open(path)
}

pub(crate) fn count_lines_in_with_buf(
    file: &mut File,
    expected_size: Option<u64>,
    buf: &mut [u8],
) -> Option<u64> {
    #[cfg(target_vendor = "apple")]
    if expected_size == Some(0) {
        return Some(0);
    }

    let mut lines = 0u64;
    let mut checked = 0usize;

    if let Some(size) = expected_size
        && size > 0
    {
        let mut remaining = size;
        let mut first = true;
        while remaining > 0 {
            let cap = if first && size > FIRST_READ_PROBE as u64 {
                FIRST_READ_PROBE.min(buf.len())
            } else {
                buf.len()
            };
            first = false;
            let want = (remaining as usize).min(cap);
            let read = read_retry(file, &mut buf[..want]).ok()?;
            if read == 0 {
                break;
            }
            if checked < BINARY_CHECK_LIMIT {
                let check_len = read.min(BINARY_CHECK_LIMIT - checked);
                if memchr::memchr(0, &buf[..check_len]).is_some() {
                    return Some(0);
                }
                checked += check_len;
            }
            lines += count_newlines(&buf[..read]);
            remaining -= read as u64;
        }
        return Some(lines);
    }

    loop {
        let read = read_retry(file, buf).ok()?;
        if read == 0 {
            return Some(lines);
        }
        if checked < BINARY_CHECK_LIMIT {
            let check_len = read.min(BINARY_CHECK_LIMIT - checked);
            if memchr::memchr(0, &buf[..check_len]).is_some() {
                return Some(0);
            }
            checked += check_len;
        }
        lines += count_newlines(&buf[..read]);
    }
}

#[cfg(unix)]
pub(crate) fn count_lines_parallel_single_file(file: &File, size: u64) -> Option<u64> {
    let mut head_buf = vec![0u8; BINARY_CHECK_LIMIT];
    let head_target = (size as usize).min(BINARY_CHECK_LIMIT);
    let mut head_offset = 0usize;
    let mut head_lines = 0u64;
    while head_offset < head_target {
        let want_end = if head_offset == 0 {
            head_target.min(FIRST_READ_PROBE)
        } else {
            head_target
        };
        let read = read_at_retry(
            file,
            &mut head_buf[head_offset..want_end],
            head_offset as u64,
        )
        .ok()?;
        if read == 0 {
            return Some(head_lines);
        }
        if memchr::memchr(0, &head_buf[head_offset..head_offset + read]).is_some() {
            return Some(0);
        }
        head_lines += count_newlines(&head_buf[head_offset..head_offset + read]);
        head_offset += read;
    }
    if (head_offset as u64) >= size {
        return Some(head_lines);
    }

    let start = head_offset as u64;
    let remaining = size - start;
    let num_chunks = remaining.div_ceil(CHUNK_SIZE);
    let threads = std::thread::available_parallelism()
        .map_or(4, |n| n.get())
        .min(num_chunks as usize)
        .max(1);

    if threads <= 1 {
        let mut offset = start;
        let mut total = head_lines;
        while offset < size {
            let want = ((size - offset) as usize).min(head_buf.len());
            let read = read_at_retry(file, &mut head_buf[..want], offset).ok()?;
            if read == 0 {
                break;
            }
            total += count_newlines(&head_buf[..read]);
            offset += read as u64;
        }
        return Some(total);
    }

    let next_chunk = AtomicU64::new(0);
    let failed = std::sync::atomic::AtomicBool::new(false);
    let extra_lines = AtomicU64::new(0);

    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut buf = vec![0u8; LINE_BUF_SIZE];
                let mut local = 0u64;
                loop {
                    if failed.load(Ordering::Relaxed) {
                        break;
                    }
                    let idx = next_chunk.fetch_add(1, Ordering::Relaxed);
                    if idx >= num_chunks {
                        break;
                    }
                    let mut off = start + idx * CHUNK_SIZE;
                    let end = (off + CHUNK_SIZE).min(size);
                    while off < end {
                        let want = ((end - off) as usize).min(buf.len());
                        match read_at_retry(file, &mut buf[..want], off) {
                            Ok(0) => break,
                            Ok(n) => {
                                local += count_newlines(&buf[..n]);
                                off += n as u64;
                            }
                            Err(_) => {
                                failed.store(true, Ordering::Relaxed);
                                return;
                            }
                        }
                    }
                }
                extra_lines.fetch_add(local, Ordering::Relaxed);
            });
        }
    });

    if failed.load(Ordering::Relaxed) {
        return None;
    }
    Some(head_lines + extra_lines.load(Ordering::Relaxed))
}

#[cfg(unix)]
pub(crate) fn scan_file_chunk(
    file: &File,
    mut offset: u64,
    end: u64,
    buf: &mut [u8],
) -> Option<u64> {
    let mut lines = 0u64;
    while offset < end {
        let want = ((end - offset) as usize).min(buf.len());
        let read = read_at_retry(file, &mut buf[..want], offset).ok()?;
        if read == 0 {
            break;
        }
        lines += count_newlines(&buf[..read]);
        offset += read as u64;
    }
    Some(lines)
}

pub(crate) fn count_lines_path(
    path: &Path,
    expected_size: Option<u64>,
    follow_root: bool,
) -> Option<u64> {
    let mut file = if follow_root {
        open_regular_follow(path).ok()?
    } else {
        open_regular_nofollow(path).ok()?
    };

    #[cfg(unix)]
    if let Some(size) = expected_size
        && size >= LARGE_FILE_THRESHOLD
    {
        return count_lines_parallel_single_file(&file, size);
    }

    let mut buf = vec![0u8; LINE_BUF_SIZE];
    count_lines_in_with_buf(&mut file, expected_size, &mut buf)
}

#[cfg(target_vendor = "apple")]
pub(crate) fn is_dataless_metadata(metadata: &std::fs::Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    metadata.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_vendor = "apple"))]
pub(crate) fn is_dataless_metadata(_metadata: &std::fs::Metadata) -> bool {
    false
}
