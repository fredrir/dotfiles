#![forbid(unsafe_code)]

use std::ffi::CStr;

pub(crate) const NAME: u32 = 0x0000_0001;
pub(crate) const DEVID: u32 = 0x0000_0002;
pub(crate) const OBJTYPE: u32 = 0x0000_0008;
pub(crate) const ACCESSMASK: u32 = 0x0002_0000;
pub(crate) const FLAGS: u32 = 0x0004_0000;
pub(crate) const FILEID: u32 = 0x0200_0000;
pub(crate) const RETURNED_ATTRS: u32 = 0x8000_0000;

pub(crate) const DIR_ENTRYCOUNT: u32 = 0x0000_0002;
pub(crate) const DIR_MOUNTSTATUS: u32 = 0x0000_0004;
pub(crate) const DIR_ALLOCSIZE: u32 = 0x0000_0008;

#[allow(dead_code)]
pub(crate) const DIR_MNTSTATUS_MNTPOINT: u32 = 0x0000_0001;
#[allow(dead_code)]
pub(crate) const DIR_MNTSTATUS_TRIGGER: u32 = 0x0000_0002;

pub(crate) const LINKCOUNT: u32 = 0x0000_0001;
pub(crate) const FILE_ALLOCSIZE: u32 = 0x0000_0004;
pub(crate) const DATALENGTH: u32 = 0x0000_0200;

pub(crate) const COMMON: u32 =
    RETURNED_ATTRS | NAME | DEVID | OBJTYPE | ACCESSMASK | FLAGS | FILEID;
pub(crate) const DIR: u32 = DIR_ENTRYCOUNT | DIR_MOUNTSTATUS | DIR_ALLOCSIZE;
pub(crate) const FILE: u32 = LINKCOUNT | FILE_ALLOCSIZE | DATALENGTH;

const FAST_CMN: u32 = RETURNED_ATTRS | NAME | DEVID | OBJTYPE | ACCESSMASK | FLAGS | FILEID;
const FAST_DIR_ALLOC: u32 = DIR_ENTRYCOUNT | DIR_MOUNTSTATUS | DIR_ALLOCSIZE;
const FAST_DIR_NOALLOC: u32 = DIR_ENTRYCOUNT | DIR_MOUNTSTATUS;
const FAST_FILE_ALLOC: u32 = LINKCOUNT | FILE_ALLOCSIZE;
const FAST_FILE_DATA: u32 = LINKCOUNT | DATALENGTH;
const FAST_FILE_BOTH: u32 = LINKCOUNT | FILE_ALLOCSIZE | DATALENGTH;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Entry<'a> {
    pub name: &'a CStr,
    pub devid: Option<i32>,
    pub objtype: Option<u32>,
    pub accessmask: Option<u32>,
    pub flags: Option<u32>,
    pub fileid: Option<u64>,
    pub entrycount: Option<u32>,
    pub mountstatus: Option<u32>,
    pub dir_allocated: Option<u64>,
    pub linkcount: Option<u32>,
    pub file_allocated: Option<u64>,
    pub bytes: Option<u64>,
}

struct Fields<'a> {
    bytes: &'a [u8],
    position: usize,
}

impl Fields<'_> {
    #[inline(always)]
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let end = self.position.checked_add(N)?;
        let value = self.bytes.get(self.position..end)?.try_into().ok()?;
        self.position = end;
        Some(value)
    }

    #[inline(always)]
    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_ne_bytes)
    }

    #[inline(always)]
    fn opt_u32(&mut self, present: bool) -> Option<Option<u32>> {
        if present {
            self.u32().map(Some)
        } else {
            Some(None)
        }
    }

    #[inline(always)]
    fn opt_size(&mut self, present: bool) -> Option<Option<u64>> {
        if present {
            u64::try_from(i64::from_ne_bytes(self.take()?))
                .ok()
                .map(Some)
        } else {
            Some(None)
        }
    }
}

#[inline(always)]
fn read_u32(slice: &[u8], at: usize) -> u32 {
    u32::from_ne_bytes([slice[at], slice[at + 1], slice[at + 2], slice[at + 3]])
}

#[inline(always)]
fn read_i32(slice: &[u8], at: usize) -> i32 {
    i32::from_ne_bytes([slice[at], slice[at + 1], slice[at + 2], slice[at + 3]])
}

#[inline(always)]
fn read_u64(slice: &[u8], at: usize) -> u64 {
    u64::from_ne_bytes([
        slice[at],
        slice[at + 1],
        slice[at + 2],
        slice[at + 3],
        slice[at + 4],
        slice[at + 5],
        slice[at + 6],
        slice[at + 7],
    ])
}

#[inline(always)]
fn read_size(slice: &[u8], at: usize) -> Option<u64> {
    u64::try_from(i64::from_ne_bytes([
        slice[at],
        slice[at + 1],
        slice[at + 2],
        slice[at + 3],
        slice[at + 4],
        slice[at + 5],
        slice[at + 6],
        slice[at + 7],
    ]))
    .ok()
}

#[inline(always)]
fn decode_name(record: &[u8], fixed_end: usize) -> Option<&CStr> {
    let offset = read_i32(record, 24);
    let name_length = read_u32(record, 28) as usize;
    let name_start = 24usize.checked_add_signed(offset as isize)?;
    if name_start < fixed_end {
        return None;
    }
    let name_end = name_start.checked_add(name_length)?;
    let name_slice = record.get(name_start..name_end)?;
    let name = CStr::from_bytes_with_nul(name_slice).ok()?;
    let bytes = name.to_bytes();
    if bytes.is_empty() || bytes == b"." || bytes == b".." || bytes.contains(&b'/') {
        return None;
    }
    Some(name)
}

#[inline]
pub(crate) fn decode(buffer: &[u8]) -> Option<(Entry<'_>, usize)> {
    if buffer.len() < 32 {
        return None;
    }
    let length = read_u32(buffer, 0) as usize;
    if length < 32 || length > buffer.len() {
        return None;
    }
    let record = &buffer[..length];
    let common = read_u32(record, 4);
    let volume = read_u32(record, 8);
    let directory = read_u32(record, 12);
    let file = read_u32(record, 16);
    let fork = read_u32(record, 20);

    // Common fast-path layouts on APFS (fixed offsets after 32-byte header):
    // 32: devid (4), 36: objtype (4), 40: accessmask (4), 44: flags (4), 48: fileid (8) -> 56
    if volume == 0 && fork == 0 && common == FAST_CMN {
        match (directory, file) {
            (0, FAST_FILE_ALLOC) if length >= 68 => {
                let name = decode_name(record, 68)?;
                return Some((
                    Entry {
                        name,
                        devid: Some(read_i32(record, 32)),
                        objtype: Some(read_u32(record, 36)),
                        accessmask: Some(read_u32(record, 40)),
                        flags: Some(read_u32(record, 44)),
                        fileid: Some(read_u64(record, 48)),
                        entrycount: None,
                        mountstatus: None,
                        dir_allocated: None,
                        linkcount: Some(read_u32(record, 56)),
                        file_allocated: Some(read_size(record, 60)?),
                        bytes: None,
                    },
                    length,
                ));
            }
            (FAST_DIR_ALLOC, 0) if length >= 72 => {
                let name = decode_name(record, 72)?;
                return Some((
                    Entry {
                        name,
                        devid: Some(read_i32(record, 32)),
                        objtype: Some(read_u32(record, 36)),
                        accessmask: Some(read_u32(record, 40)),
                        flags: Some(read_u32(record, 44)),
                        fileid: Some(read_u64(record, 48)),
                        entrycount: Some(read_u32(record, 56)),
                        mountstatus: Some(read_u32(record, 60)),
                        dir_allocated: Some(read_size(record, 64)?),
                        linkcount: None,
                        file_allocated: None,
                        bytes: None,
                    },
                    length,
                ));
            }
            (0, FAST_FILE_DATA) if length >= 68 => {
                let name = decode_name(record, 68)?;
                return Some((
                    Entry {
                        name,
                        devid: Some(read_i32(record, 32)),
                        objtype: Some(read_u32(record, 36)),
                        accessmask: Some(read_u32(record, 40)),
                        flags: Some(read_u32(record, 44)),
                        fileid: Some(read_u64(record, 48)),
                        entrycount: None,
                        mountstatus: None,
                        dir_allocated: None,
                        linkcount: Some(read_u32(record, 56)),
                        file_allocated: None,
                        bytes: Some(read_size(record, 60)?),
                    },
                    length,
                ));
            }
            (FAST_DIR_NOALLOC, 0) if length >= 64 => {
                let name = decode_name(record, 64)?;
                return Some((
                    Entry {
                        name,
                        devid: Some(read_i32(record, 32)),
                        objtype: Some(read_u32(record, 36)),
                        accessmask: Some(read_u32(record, 40)),
                        flags: Some(read_u32(record, 44)),
                        fileid: Some(read_u64(record, 48)),
                        entrycount: Some(read_u32(record, 56)),
                        mountstatus: Some(read_u32(record, 60)),
                        dir_allocated: None,
                        linkcount: None,
                        file_allocated: None,
                        bytes: None,
                    },
                    length,
                ));
            }
            (0, FAST_FILE_BOTH) if length >= 76 => {
                let name = decode_name(record, 76)?;
                return Some((
                    Entry {
                        name,
                        devid: Some(read_i32(record, 32)),
                        objtype: Some(read_u32(record, 36)),
                        accessmask: Some(read_u32(record, 40)),
                        flags: Some(read_u32(record, 44)),
                        fileid: Some(read_u64(record, 48)),
                        entrycount: None,
                        mountstatus: None,
                        dir_allocated: None,
                        linkcount: Some(read_u32(record, 56)),
                        file_allocated: Some(read_size(record, 60)?),
                        bytes: Some(read_size(record, 68)?),
                    },
                    length,
                ));
            }
            _ => {}
        }
    }

    decode_general(record, length, common, volume, directory, file, fork)
}

fn decode_general(
    record: &[u8],
    length: usize,
    common: u32,
    volume: u32,
    directory: u32,
    file: u32,
    fork: u32,
) -> Option<(Entry<'_>, usize)> {
    if common & (RETURNED_ATTRS | NAME) != RETURNED_ATTRS | NAME
        || common & !COMMON != 0
        || volume != 0
        || directory & !DIR != 0
        || file & !FILE != 0
        || fork != 0
    {
        return None;
    }

    let mut fields = Fields {
        bytes: record,
        position: 24,
    };

    let reference = fields.position;
    let offset = i32::from_ne_bytes(fields.take()?);
    let name_length = fields.u32()? as usize;
    let name_start = reference.checked_add_signed(offset as isize)?;
    let name_end = name_start.checked_add(name_length)?;

    let devid = fields.opt_u32(common & DEVID != 0)?.map(|v| v as i32);
    let objtype = fields.opt_u32(common & OBJTYPE != 0)?;
    let accessmask = fields.opt_u32(common & ACCESSMASK != 0)?;
    let flags = fields.opt_u32(common & FLAGS != 0)?;
    let fileid = if common & FILEID != 0 {
        Some(u64::from_ne_bytes(fields.take()?))
    } else {
        None
    };

    let entrycount = fields.opt_u32(directory & DIR_ENTRYCOUNT != 0)?;
    let mountstatus = fields.opt_u32(directory & DIR_MOUNTSTATUS != 0)?;
    let dir_allocated = fields.opt_size(directory & DIR_ALLOCSIZE != 0)?;

    let linkcount = fields.opt_u32(file & LINKCOUNT != 0)?;
    let file_allocated = fields.opt_size(file & FILE_ALLOCSIZE != 0)?;
    let bytes = fields.opt_size(file & DATALENGTH != 0)?;

    if name_start < fields.position {
        return None;
    }
    let name = CStr::from_bytes_with_nul(record.get(name_start..name_end)?).ok()?;
    let name_bytes = name.to_bytes();
    if name_bytes.is_empty()
        || name_bytes == b"."
        || name_bytes == b".."
        || name_bytes.contains(&b'/')
    {
        return None;
    }

    Some((
        Entry {
            name,
            devid,
            objtype,
            accessmask,
            flags,
            fileid,
            entrycount,
            mountstatus,
            dir_allocated,
            linkcount,
            file_allocated,
            bytes,
        },
        length,
    ))
}
