use std::ffi::{CStr, CString, OsStr};
use std::fs::File;
use std::os::fd::{AsFd, AsRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use rustix::fs::{Mode, OFlags, fstat, open, openat};
use rustix::io::Errno;
use workstation::path;

use crate::bulk_decode::{self, DIR_MNTSTATUS_MNTPOINT, DIR_MNTSTATUS_TRIGGER, decode};
use crate::lines::{
    BINARY_CHECK_LIMIT, CHUNK_SIZE, FIRST_READ_PROBE, LARGE_FILE_THRESHOLD, LINE_BUF_SIZE,
    SF_DATALESS, count_lines_in_with_buf, count_newlines, scan_file_chunk,
};
use crate::tree::{
    InodeClaims, Link, Measure, NONE, Options, Row, RowKind, VisibleTable, Walked, WorkerLocal,
    finalize_walk,
};
use crate::walk as portable_walk;

const VREG: u32 = 1;
const VDIR: u32 = 2;
const VLNK: u32 = 5;

const SF_FIRMLINK: u32 = 0x0080_0000;

const INITIAL_BATCH_SIZE: usize = 16 * 1024;
const FULL_BATCH_SIZE: usize = 64 * 1024;
const MAX_PARENT_FDS: usize = 64;
const INLINE_FILE_LIMIT: usize = 8;
const INLINE_FILE_MAX_BYTES: u64 = 64 * 1024;
const SMALL_TREE_DIR_BUDGET: usize = 4;

const DEFAULT_WALK_THREADS: usize = 5;
const DEFAULT_LINE_THREADS: usize = 4;

fn target_threads(lines: bool) -> usize {
    let cap = if lines {
        DEFAULT_LINE_THREADS
    } else {
        DEFAULT_WALK_THREADS
    };
    if let Ok(raw) = std::env::var("SIZE_THREADS")
        && let Ok(parsed) = raw.parse::<usize>()
        && parsed > 0
    {
        return parsed.min(32);
    }
    std::thread::available_parallelism()
        .map_or(cap, |cores| cores.get().min(cap))
        .max(1)
}

struct FdBudget {
    open: AtomicUsize,
    limit: usize,
}

impl FdBudget {
    fn new(limit: usize) -> FdBudget {
        FdBudget {
            open: AtomicUsize::new(0),
            limit,
        }
    }

    #[inline]
    fn try_acquire(&self) -> bool {
        let mut current = self.open.load(Ordering::Relaxed);
        loop {
            if current >= self.limit {
                return false;
            }
            match self.open.compare_exchange_weak(
                current,
                current + 1,
                Ordering::Acquire,
                Ordering::Relaxed,
            ) {
                Ok(_) => return true,
                Err(actual) => current = actual,
            }
        }
    }

    #[inline]
    fn release(&self) {
        self.open.fetch_sub(1, Ordering::Release);
    }
}

struct Dir(OwnedFd);

struct PermittedDir {
    dir: Dir,
    budget: Arc<FdBudget>,
}

impl Drop for PermittedDir {
    fn drop(&mut self) {
        self.budget.release();
    }
}

struct PathSeg {
    parent: Option<Arc<PathSeg>>,
    name: CString,
}

impl PathSeg {
    fn new(parent: Option<Arc<PathSeg>>, name: &[u8]) -> Option<Arc<PathSeg>> {
        Some(Arc::new(PathSeg {
            parent,
            name: CString::new(name).ok()?,
        }))
    }

    #[inline]
    fn leaf_cstr(&self) -> &CStr {
        self.name.as_c_str()
    }

    fn write_relative(seg: Option<&Arc<PathSeg>>, out: &mut Vec<u8>) {
        out.clear();
        let Some(mut cur) = seg else {
            return;
        };
        let mut parts: Vec<&[u8]> = Vec::with_capacity(16);
        loop {
            parts.push(cur.name.as_bytes());
            match &cur.parent {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        for (idx, part) in parts.iter().rev().enumerate() {
            if idx > 0 {
                out.push(b'/');
            }
            out.extend_from_slice(part);
        }
    }

    fn collect_segments(seg: Option<&Arc<PathSeg>>, out: &mut Vec<CString>) {
        out.clear();
        let Some(mut cur) = seg else {
            return;
        };
        loop {
            out.push(cur.name.clone());
            match &cur.parent {
                Some(parent) => cur = parent,
                None => break,
            }
        }
        out.reverse();
    }
}

struct Status {
    device: u64,
    bytes: u64,
}

impl Dir {
    fn open_root(path: &Path) -> Option<Dir> {
        open(
            path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .ok()
        .map(Dir)
    }

    fn open_child(&self, name: &CStr) -> Result<Dir, Errno> {
        openat(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(Dir)
    }

    fn open_rel_path(&self, rel: &CStr) -> Result<Dir, Errno> {
        let flags = OFlags::RDONLY
            | OFlags::DIRECTORY
            | OFlags::CLOEXEC
            | OFlags::from_bits_retain(libc::O_NOFOLLOW_ANY as u32);
        openat(&self.0, rel, flags, Mode::empty()).map(Dir)
    }

    fn open_file(&self, name: &CStr) -> Result<File, Errno> {
        openat(
            &self.0,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
    }

    fn open_rel_file(&self, rel: &CStr) -> Result<File, Errno> {
        let flags = OFlags::RDONLY
            | OFlags::NONBLOCK
            | OFlags::CLOEXEC
            | OFlags::from_bits_retain(libc::O_NOFOLLOW_ANY as u32);
        openat(&self.0, rel, flags, Mode::empty()).map(File::from)
    }

    fn status(&self) -> Option<Status> {
        let stat = fstat(self.0.as_fd()).ok()?;
        Some(Status {
            device: stat.st_dev as u64,
            bytes: (stat.st_blocks as u64) * 512,
        })
    }
}

#[derive(Clone, Copy)]
struct AttrSpec {
    common: u32,
    dir: u32,
    file: u32,
    need_alloc: bool,
    need_exec: bool,
}

impl AttrSpec {
    fn for_options(options: &Options, parity_bytes: bool) -> AttrSpec {
        let common = bulk_decode::RETURNED_ATTRS
            | bulk_decode::NAME
            | bulk_decode::DEVID
            | bulk_decode::OBJTYPE
            | bulk_decode::ACCESSMASK
            | bulk_decode::FLAGS
            | bulk_decode::FILEID;

        let need_alloc = !options.apparent && (parity_bytes || !options.lines);
        let need_data = options.apparent || options.lines;

        let mut dir = bulk_decode::DIR_ENTRYCOUNT | bulk_decode::DIR_MOUNTSTATUS;
        if need_alloc {
            dir |= bulk_decode::DIR_ALLOCSIZE;
        }

        let mut file = bulk_decode::LINKCOUNT;
        if need_alloc {
            file |= bulk_decode::FILE_ALLOCSIZE;
        }
        if need_data {
            file |= bulk_decode::DATALENGTH;
        }

        AttrSpec {
            common,
            dir,
            file,
            need_alloc,
            need_exec: options.need_exec,
        }
    }

    fn attrlist(self) -> libc::attrlist {
        libc::attrlist {
            bitmapcount: libc::ATTR_BIT_MAP_COUNT,
            reserved: 0,
            commonattr: self.common,
            volattr: 0,
            dirattr: self.dir,
            fileattr: self.file,
            forkattr: 0,
        }
    }
}

#[allow(unsafe_code)]
fn next_batch(dir: &Dir, list: &mut libc::attrlist, buffer: &mut [u8]) -> Option<usize> {
    loop {
        // SAFETY: Dir owns a valid readable directory fd, `list` is fully initialized,
        // `buffer` is exclusively borrowed for the duration of the syscall with its exact length,
        // and callers consume any borrowed entry names before reusing `buffer`.
        let count = unsafe {
            libc::getattrlistbulk(
                dir.0.as_raw_fd(),
                (list as *mut libc::attrlist).cast(),
                buffer.as_mut_ptr().cast(),
                buffer.len(),
                0,
            )
        };
        if count >= 0 {
            return Some(count as usize);
        }
        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return None;
    }
}

enum DirSource {
    Open(Dir),
    FromParent(Arc<PermittedDir>),
    FromRoot,
    RelPath,
}

struct DirTask {
    source: DirSource,
    path: Option<Arc<PathSeg>>,
    depth: usize,
    acc_id: u32,
    own_bytes: u64,
    expected_entries: Option<u32>,
    need_fstat: bool,
    visible: bool,
}

enum FileSource {
    Parent(Arc<PermittedDir>, CString),
    Root(CString),
    RelPath(Option<Arc<PathSeg>>, CString),
}

struct FileTask {
    source: FileSource,
    size: u64,
    bytes: u64,
    acc_id: u32,
    visible: Option<VisibleFileMeta>,
    link: Option<LinkMeta>,
}

struct VisibleFileMeta {
    name: String,
    kind: RowKind,
    executable: bool,
}

struct LinkMeta {
    file: (u64, u64),
    path: Vec<u8>,
    counted: bool,
}

struct LargeFileAcc {
    file: File,
    size: u64,
    bytes: u64,
    acc_id: u32,
    meta: Mutex<Option<(Option<VisibleFileMeta>, Option<LinkMeta>)>>,
    lines: AtomicU64,
    failed: AtomicBool,
    remaining: AtomicUsize,
}

struct ChunkTask {
    shared: Arc<LargeFileAcc>,
    offset: u64,
    end: u64,
}

enum WorkItem {
    File(FileTask),
    Chunk(ChunkTask),
}

struct SharedQueue {
    dirs: Vec<DirTask>,
    work: Vec<WorkItem>,
    waiting: usize,
    done: bool,
}

struct Context<'a> {
    options: &'a Options,
    spec: AttrSpec,
    scalar_dedupe: bool,
    root_path: &'a Path,
    root_dir: Dir,
    budget: Arc<FdBudget>,
    visible: Mutex<VisibleTable>,
    inodes: InodeClaims,
    queue: Mutex<SharedQueue>,
    wake: Condvar,
    idle_hint: AtomicUsize,
}

struct WorkerScratch {
    batch_buf: Vec<u8>,
    line_buf: Vec<u8>,
    rel_buf: Vec<u8>,
    cstr_buf: Vec<u8>,
    seg_buf: Vec<CString>,
    here_bytes: Vec<u8>,
    path_buf: Vec<u8>,
    child_dirs: Vec<PendingChildDir>,
    child_dir_names: Vec<u8>,
    deferred_files: Vec<PendingFile>,
    deferred_file_names: Vec<u8>,
    staged_rows: Vec<Row>,
    staged_links: Vec<Link>,
    staged_linked_rows: Vec<(usize, Row)>,
    claimed_inodes: Vec<(u64, u64)>,
    local: WorkerLocal,
}

impl WorkerScratch {
    fn new(initial_batch: usize) -> WorkerScratch {
        WorkerScratch {
            batch_buf: vec![0u8; initial_batch],
            line_buf: Vec::new(),
            rel_buf: Vec::with_capacity(256),
            cstr_buf: Vec::with_capacity(256),
            seg_buf: Vec::new(),
            here_bytes: Vec::with_capacity(256),
            path_buf: Vec::with_capacity(256),
            child_dirs: Vec::with_capacity(32),
            child_dir_names: Vec::with_capacity(512),
            deferred_files: Vec::new(),
            deferred_file_names: Vec::new(),
            staged_rows: Vec::new(),
            staged_links: Vec::new(),
            staged_linked_rows: Vec::new(),
            claimed_inodes: Vec::new(),
            local: WorkerLocal::default(),
        }
    }
}

#[inline]
fn ensure_line_buf(buf: &mut Vec<u8>) {
    if buf.is_empty() {
        buf.resize(LINE_BUF_SIZE, 0);
    }
}

struct PendingChildDir {
    name_start: usize,
    name_len: usize,
    visible: bool,
    depth: usize,
    own_bytes: u64,
    expected_entries: Option<u32>,
    need_fstat: bool,
}

struct PendingFile {
    name_start: usize,
    name_len: usize,
    size: u64,
    bytes: u64,
    visible: Option<(RowKind, bool)>,
    link_file: Option<(u64, u64)>,
    link_counted: bool,
}

pub(crate) fn walk(options: &Options, target: &Path) -> Option<Walked> {
    walk_with_mode(options, target, false)
}

#[cfg(test)]
pub(crate) fn walk_parity(options: &Options, target: &Path) -> Option<Walked> {
    walk_with_mode(options, target, true)
}

fn walk_with_mode(options: &Options, target: &Path, parity_bytes: bool) -> Option<Walked> {
    let root_dir = Dir::open_root(target)?;
    let spec = AttrSpec::for_options(options, parity_bytes);
    let ctx = Context {
        options,
        spec,
        scalar_dedupe: options.display_depth == 0,
        root_path: target,
        root_dir,
        budget: Arc::new(FdBudget::new(MAX_PARENT_FDS)),
        visible: Mutex::new(VisibleTable::default()),
        inodes: InodeClaims::new(),
        queue: Mutex::new(SharedQueue {
            dirs: Vec::new(),
            work: Vec::new(),
            waiting: 0,
            done: false,
        }),
        wake: Condvar::new(),
        idle_hint: AtomicUsize::new(0),
    };

    let mut scratch = WorkerScratch::new(INITIAL_BATCH_SIZE);
    let mut local_dirs: Vec<DirTask> = Vec::new();
    let mut local_work: Vec<WorkItem> = Vec::new();

    if !process_dir_owned(
        &ctx,
        None,
        None,
        0,
        NONE,
        None,
        &mut scratch,
        &mut local_dirs,
        &mut local_work,
    ) {
        return None;
    }

    let mut processed = 1usize;
    while processed < SMALL_TREE_DIR_BUDGET
        && local_dirs.len() <= 2
        && local_work.len() < 16
        && !(local_dirs.is_empty() && local_work.is_empty())
    {
        if let Some(task) = local_dirs.pop() {
            run_dir_task(&ctx, task, &mut scratch, &mut local_dirs, &mut local_work);
            processed += 1;
        } else if let Some(item) = local_work.pop() {
            run_work_item(&ctx, item, &mut scratch, &mut local_work);
        }
    }

    if local_dirs.is_empty() && local_work.is_empty() {
        let visible = ctx.visible.into_inner().unwrap();
        return Some(finalize_walk(visible, vec![scratch.local]));
    }

    if scratch.batch_buf.len() < FULL_BATCH_SIZE {
        scratch.batch_buf.resize(FULL_BATCH_SIZE, 0);
    }

    let num_threads = target_threads(options.lines);
    if num_threads <= 1 {
        while !local_dirs.is_empty() || !local_work.is_empty() {
            if let Some(task) = local_dirs.pop() {
                run_dir_task(&ctx, task, &mut scratch, &mut local_dirs, &mut local_work);
            } else if let Some(item) = local_work.pop() {
                run_work_item(&ctx, item, &mut scratch, &mut local_work);
            }
        }
        let visible = ctx.visible.into_inner().unwrap();
        return Some(finalize_walk(visible, vec![scratch.local]));
    }

    {
        let mut q = ctx.queue.lock().unwrap();
        q.dirs.append(&mut local_dirs);
        q.work.append(&mut local_work);
    }

    let mut locals = Vec::with_capacity(num_threads);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(num_threads - 1);
        for _ in 1..num_threads {
            handles.push(scope.spawn(|| {
                let mut helper_scratch = WorkerScratch::new(FULL_BATCH_SIZE);
                worker_loop(&ctx, num_threads, &mut helper_scratch);
                helper_scratch.local
            }));
        }

        worker_loop(&ctx, num_threads, &mut scratch);
        locals.push(scratch.local);

        for handle in handles {
            locals.push(handle.join().unwrap());
        }
    });

    let visible = ctx.visible.into_inner().unwrap();
    Some(finalize_walk(visible, locals))
}

fn worker_loop(ctx: &Context<'_>, num_threads: usize, scratch: &mut WorkerScratch) {
    let mut local_dirs: Vec<DirTask> = Vec::with_capacity(32);
    let mut local_work: Vec<WorkItem> = Vec::with_capacity(64);

    loop {
        if let Some(task) = local_dirs.pop() {
            if !local_dirs.is_empty()
                && (ctx.idle_hint.load(Ordering::Relaxed) > 0 || local_dirs.len() >= 24)
            {
                let share = (local_dirs.len() / 2).clamp(1, 16);
                let split = local_dirs.len() - share;
                let mut q = ctx.queue.lock().unwrap();
                q.dirs.extend(local_dirs.drain(split..));
                if q.waiting == 1 {
                    ctx.wake.notify_one();
                } else if q.waiting > 0 {
                    ctx.wake.notify_all();
                }
            }
            run_dir_task(ctx, task, scratch, &mut local_dirs, &mut local_work);
            if !local_work.is_empty() && ctx.idle_hint.load(Ordering::Relaxed) > 0 {
                let mut q = ctx.queue.lock().unwrap();
                q.work.append(&mut local_work);
                if q.waiting == 1 {
                    ctx.wake.notify_one();
                } else if q.waiting > 0 {
                    ctx.wake.notify_all();
                }
            }
            continue;
        }

        if let Some(item) = local_work.pop() {
            if !local_work.is_empty()
                && (ctx.idle_hint.load(Ordering::Relaxed) > 0 || local_work.len() >= 32)
            {
                let share = (local_work.len() / 2).clamp(1, 32);
                let split = local_work.len() - share;
                let mut q = ctx.queue.lock().unwrap();
                q.work.extend(local_work.drain(split..));
                if q.waiting == 1 {
                    ctx.wake.notify_one();
                } else if q.waiting > 0 {
                    ctx.wake.notify_all();
                }
            }
            run_work_item(ctx, item, scratch, &mut local_work);
            continue;
        }

        let mut q = ctx.queue.lock().unwrap();
        loop {
            if !q.dirs.is_empty() {
                let take = (q.dirs.len() / num_threads).clamp(1, 4).min(q.dirs.len());
                let split = q.dirs.len() - take;
                local_dirs.extend(q.dirs.drain(split..));
                break;
            }
            if !q.work.is_empty() {
                let take = (q.work.len() / num_threads).clamp(1, 16).min(q.work.len());
                let split = q.work.len() - take;
                local_work.extend(q.work.drain(split..));
                break;
            }
            if q.done {
                return;
            }
            q.waiting += 1;
            ctx.idle_hint.store(q.waiting, Ordering::Relaxed);
            if q.waiting == num_threads {
                q.done = true;
                ctx.wake.notify_all();
                return;
            }
            q = ctx.wake.wait(q).unwrap();
            q.waiting -= 1;
            ctx.idle_hint.store(q.waiting, Ordering::Relaxed);
        }
    }
}

fn open_dir_by_path(
    ctx: &Context<'_>,
    seg: Option<&Arc<PathSeg>>,
    scratch: &mut WorkerScratch,
) -> Result<Dir, Errno> {
    PathSeg::write_relative(seg, &mut scratch.rel_buf);
    if scratch.rel_buf.len() < 1000 {
        scratch.cstr_buf.clear();
        scratch.cstr_buf.extend_from_slice(&scratch.rel_buf);
        scratch.cstr_buf.push(0);
        if let Ok(cstr) = CStr::from_bytes_with_nul(&scratch.cstr_buf) {
            match ctx.root_dir.open_rel_path(cstr) {
                Ok(dir) => return Ok(dir),
                Err(err) if err != Errno::NAMETOOLONG => return Err(err),
                Err(_) => {}
            }
        }
    }

    PathSeg::collect_segments(seg, &mut scratch.seg_buf);
    let mut current: Option<Dir> = None;
    for part in &scratch.seg_buf {
        let parent = current.as_ref().unwrap_or(&ctx.root_dir);
        let next = parent.open_child(part.as_c_str())?;
        current = Some(next);
    }
    current.ok_or(Errno::NOENT)
}

fn open_file_by_path(
    ctx: &Context<'_>,
    parent_seg: Option<&Arc<PathSeg>>,
    leaf: &CStr,
    scratch: &mut WorkerScratch,
) -> Result<File, Errno> {
    if parent_seg.is_none() {
        return ctx.root_dir.open_file(leaf);
    }
    PathSeg::write_relative(parent_seg, &mut scratch.rel_buf);
    let total_len = scratch.rel_buf.len() + 1 + leaf.to_bytes().len();
    if total_len < 1000 {
        scratch.cstr_buf.clear();
        scratch.cstr_buf.extend_from_slice(&scratch.rel_buf);
        scratch.cstr_buf.push(b'/');
        scratch.cstr_buf.extend_from_slice(leaf.to_bytes_with_nul());
        if let Ok(cstr) = CStr::from_bytes_with_nul(&scratch.cstr_buf) {
            match ctx.root_dir.open_rel_file(cstr) {
                Ok(file) => return Ok(file),
                Err(err) if err != Errno::NAMETOOLONG => return Err(err),
                Err(_) => {}
            }
        }
    }
    let dir = open_dir_by_path(ctx, parent_seg, scratch)?;
    dir.open_file(leaf)
}

fn run_dir_task(
    ctx: &Context<'_>,
    mut task: DirTask,
    scratch: &mut WorkerScratch,
    local_dirs: &mut Vec<DirTask>,
    local_work: &mut Vec<WorkItem>,
) {
    loop {
        let dir = match task.source {
            DirSource::Open(dir) => dir,
            DirSource::FromParent(parent) => {
                let opened = task
                    .path
                    .as_ref()
                    .ok_or(Errno::NOENT)
                    .and_then(|seg| parent.dir.open_child(seg.leaf_cstr()));
                drop(parent);
                match opened {
                    Ok(dir) => dir,
                    Err(_) => {
                        record_unreadable_dir(
                            ctx,
                            task.path.as_ref(),
                            task.acc_id,
                            task.own_bytes,
                            task.visible,
                            scratch,
                        );
                        return;
                    }
                }
            }
            DirSource::FromRoot => {
                let opened = task
                    .path
                    .as_ref()
                    .ok_or(Errno::NOENT)
                    .and_then(|seg| ctx.root_dir.open_child(seg.leaf_cstr()));
                match opened {
                    Ok(dir) => dir,
                    Err(_) => {
                        record_unreadable_dir(
                            ctx,
                            task.path.as_ref(),
                            task.acc_id,
                            task.own_bytes,
                            task.visible,
                            scratch,
                        );
                        return;
                    }
                }
            }
            DirSource::RelPath => match open_dir_by_path(ctx, task.path.as_ref(), scratch) {
                Ok(dir) => dir,
                Err(_) => {
                    record_unreadable_dir(
                        ctx,
                        task.path.as_ref(),
                        task.acc_id,
                        task.own_bytes,
                        task.visible,
                        scratch,
                    );
                    return;
                }
            },
        };

        let mut own_bytes = if ctx.spec.need_alloc {
            task.own_bytes
        } else {
            0
        };
        if task.need_fstat
            && let Some(status) = dir.status()
        {
            if ctx.options.skips_device(status.device) {
                return;
            }
            if ctx.spec.need_alloc {
                own_bytes = status.bytes;
            }
        }

        let acc_id = if task.visible {
            PathSeg::write_relative(task.path.as_ref(), &mut scratch.rel_buf);
            let name = String::from_utf8_lossy(&scratch.rel_buf).into_owned();
            ctx.visible.lock().unwrap().register_dir(task.acc_id, name)
        } else {
            task.acc_id
        };

        if own_bytes > 0 {
            let m = Measure {
                bytes: own_bytes,
                ..Measure::default()
            };
            scratch.local.total.add(m);
            scratch.local.add_to_acc(acc_id, m);
        }

        let prev_dir_len = local_dirs.len();
        let ok = process_dir_owned(
            ctx,
            Some(dir),
            task.path.clone(),
            task.depth,
            acc_id,
            task.expected_entries,
            scratch,
            local_dirs,
            local_work,
        );

        if !ok {
            PathSeg::write_relative(task.path.as_ref(), &mut scratch.rel_buf);
            let rel_path = PathBuf::from(OsStr::from_bytes(&scratch.rel_buf));
            let full_path = ctx.root_path.join(&rel_path);
            ensure_line_buf(&mut scratch.line_buf);
            let mut visible = ctx.visible.lock().unwrap();
            portable_walk::walk_subtree_into(
                ctx.options,
                &full_path,
                &rel_path,
                task.depth,
                acc_id,
                &ctx.inodes,
                &mut visible,
                &mut scratch.local,
                &mut scratch.line_buf,
            );
            return;
        }

        if local_dirs.len() == prev_dir_len + 1 && local_work.is_empty() {
            task = local_dirs.pop().unwrap();
            continue;
        }
        return;
    }
}

fn record_unreadable_dir(
    ctx: &Context<'_>,
    path: Option<&Arc<PathSeg>>,
    acc_id: u32,
    own_bytes: u64,
    visible: bool,
    scratch: &mut WorkerScratch,
) {
    let mut own = Measure {
        unreadable: 1,
        ..Measure::default()
    };
    if ctx.spec.need_alloc {
        own.bytes = own_bytes;
    }
    scratch.local.total.add(own);
    if visible {
        PathSeg::write_relative(path, &mut scratch.rel_buf);
        let name = String::from_utf8_lossy(&scratch.rel_buf).into_owned();
        let child_acc = ctx.visible.lock().unwrap().register_dir(acc_id, name);
        scratch.local.add_to_acc(child_acc, own);
    } else {
        scratch.local.add_to_acc(acc_id, own);
    }
}

#[allow(clippy::too_many_arguments)]
fn process_dir_owned(
    ctx: &Context<'_>,
    owned_dir: Option<Dir>,
    path_seg: Option<Arc<PathSeg>>,
    depth: usize,
    acc_id: u32,
    expected_entries: Option<u32>,
    scratch: &mut WorkerScratch,
    local_dirs: &mut Vec<DirTask>,
    local_work: &mut Vec<WorkItem>,
) -> bool {
    let is_root = owned_dir.is_none();
    let dir: &Dir = owned_dir.as_ref().unwrap_or(&ctx.root_dir);

    let options = ctx.options;
    let spec = ctx.spec;
    let has_filter = !options.ignore.is_empty() || options.device.is_some();
    let wants_paths = options.ignore.wants_paths();
    let can_show = depth < options.display_depth;

    scratch.here_bytes.clear();
    let mut here_loaded = false;
    if path_seg.is_some() && (can_show || wants_paths) {
        PathSeg::write_relative(path_seg.as_ref(), &mut scratch.here_bytes);
        here_loaded = true;
    }

    let mut list = spec.attrlist();
    let mut dir_measure = Measure::default();
    scratch.child_dirs.clear();
    scratch.child_dir_names.clear();
    scratch.deferred_files.clear();
    scratch.deferred_file_names.clear();
    scratch.staged_rows.clear();
    scratch.staged_links.clear();
    scratch.staged_linked_rows.clear();
    scratch.claimed_inodes.clear();
    let mut inline_files_counted = 0usize;
    let mut seen_entries = 0u32;

    loop {
        let Some(count) = next_batch(dir, &mut list, &mut scratch.batch_buf) else {
            unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
            return false;
        };
        if count == 0 {
            break;
        }
        seen_entries = seen_entries.saturating_add(count as u32);

        let mut cursor = scratch.batch_buf.as_slice();
        for _ in 0..count {
            let Some((found, length)) = decode(cursor) else {
                unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                return false;
            };
            cursor = match cursor.get(length..) {
                Some(rest) => rest,
                None => {
                    unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                    return false;
                }
            };

            let Some(objtype) = found.objtype else {
                unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                return false;
            };

            let name_bytes = found.name.to_bytes();
            if has_filter {
                if options.device.is_some() {
                    let Some(devid) = found.devid else {
                        unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                        return false;
                    };
                    if options.skips_device(devid as u64) {
                        continue;
                    }
                }
                if options.ignore.skips_name_bytes(name_bytes) {
                    continue;
                }
                if wants_paths {
                    build_rel_bytes(&scratch.here_bytes, name_bytes, &mut scratch.path_buf);
                    if options.ignore.skips_path_bytes(&scratch.path_buf) {
                        continue;
                    }
                }
            }

            let visible = can_show && (options.all || !path::hidden(OsStr::from_bytes(name_bytes)));

            if objtype == VDIR {
                let mnt = found.mountstatus;
                if let Some(status) = mnt
                    && options.device.is_some()
                    && (status & (DIR_MNTSTATUS_MNTPOINT | DIR_MNTSTATUS_TRIGGER)) != 0
                {
                    continue;
                }
                let trusted_ecnt = if mnt == Some(0)
                    && found
                        .flags
                        .is_some_and(|f| (f & (SF_FIRMLINK | SF_DATALESS)) == 0)
                {
                    found.entrycount
                } else {
                    None
                };

                // Empty, world-rx, non-mountpoint, non-firmlink directory: skip openat/bulk/close!
                if trusted_ecnt == Some(0)
                    && found.accessmask.is_some_and(|m| (m & 0o555) == 0o555)
                    && (!spec.need_alloc || found.dir_allocated.is_some())
                {
                    let own = Measure {
                        bytes: if spec.need_alloc {
                            found.dir_allocated.unwrap_or(0)
                        } else {
                            0
                        },
                        ..Measure::default()
                    };
                    dir_measure.add(own);
                    if visible {
                        if path_seg.is_some() && !here_loaded {
                            PathSeg::write_relative(path_seg.as_ref(), &mut scratch.here_bytes);
                            here_loaded = true;
                        }
                        build_rel_bytes(&scratch.here_bytes, name_bytes, &mut scratch.path_buf);
                        scratch.staged_rows.push(Row {
                            name: String::from_utf8_lossy(&scratch.path_buf).into_owned(),
                            kind: RowKind::Directory,
                            executable: false,
                            measure: own,
                        });
                    }
                    continue;
                }

                let need_fstat = match mnt {
                    None => options.device.is_some() || spec.need_alloc,
                    Some(status) => {
                        (status & (DIR_MNTSTATUS_MNTPOINT | DIR_MNTSTATUS_TRIGGER)) != 0
                            || (spec.need_alloc && found.dir_allocated.is_none())
                    }
                };
                let name_start = scratch.child_dir_names.len();
                scratch.child_dir_names.extend_from_slice(name_bytes);
                scratch.child_dirs.push(PendingChildDir {
                    name_start,
                    name_len: name_bytes.len(),
                    visible,
                    depth: if visible {
                        depth + 1
                    } else {
                        options.display_depth
                    },
                    own_bytes: found.dir_allocated.unwrap_or(0),
                    expected_entries: trusted_ecnt.filter(|&n| n > 0),
                    need_fstat,
                });
                continue;
            }

            let entry_bytes = if options.apparent {
                let Some(len) = found.bytes else {
                    unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                    return false;
                };
                len
            } else if spec.need_alloc {
                let Some(alloc) = found.file_allocated else {
                    unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                    return false;
                };
                alloc
            } else {
                0
            };

            let executable = if visible && spec.need_exec {
                let Some(mask) = found.accessmask else {
                    unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                    return false;
                };
                mask & 0o111 != 0
            } else {
                false
            };

            let linkcount = found.linkcount.unwrap_or(1);
            let link_file = if linkcount > 1 {
                let (Some(devid), Some(fileid)) = (found.devid, found.fileid) else {
                    unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                    return false;
                };
                Some((devid as u64, fileid))
            } else {
                None
            };

            // Scalar mode (no rows): dedupe hardlinks on the fly with zero Link/path allocations!
            if ctx.scalar_dedupe
                && let Some(file_key) = link_file
            {
                if !ctx.inodes.claim(file_key) {
                    continue;
                }
                scratch.claimed_inodes.push(file_key);
                if options.lines && objtype == VREG {
                    let Some(data_len) = found.bytes else {
                        unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                        return false;
                    };
                    if found.flags.is_some_and(|flags| flags & SF_DATALESS != 0) {
                        dir_measure.add(Measure {
                            bytes: entry_bytes,
                            dataless: 1,
                            ..Measure::default()
                        });
                        continue;
                    }
                    if data_len == 0 && found.accessmask.is_some_and(|mask| (mask & 0o444) == 0o444)
                    {
                        dir_measure.bytes += entry_bytes;
                        continue;
                    }
                    if inline_files_counted < INLINE_FILE_LIMIT && data_len <= INLINE_FILE_MAX_BYTES
                    {
                        inline_files_counted += 1;
                        ensure_line_buf(&mut scratch.line_buf);
                        let mut m = Measure {
                            bytes: entry_bytes,
                            ..Measure::default()
                        };
                        match dir.open_file(found.name) {
                            Ok(mut file) => match count_lines_in_with_buf(
                                &mut file,
                                Some(data_len),
                                &mut scratch.line_buf,
                            ) {
                                Some(lines) => m.lines = lines,
                                None => m.unreadable = 1,
                            },
                            Err(_) => m.unreadable = 1,
                        }
                        dir_measure.add(m);
                    } else {
                        let name_start = scratch.deferred_file_names.len();
                        scratch.deferred_file_names.extend_from_slice(name_bytes);
                        scratch.deferred_files.push(PendingFile {
                            name_start,
                            name_len: name_bytes.len(),
                            size: data_len,
                            bytes: entry_bytes,
                            visible: None,
                            link_file: None,
                            link_counted: true,
                        });
                    }
                } else {
                    dir_measure.bytes += entry_bytes;
                }
                continue;
            }

            if options.lines && objtype == VREG {
                let Some(data_len) = found.bytes else {
                    unclaim_all(&ctx.inodes, &scratch.claimed_inodes);
                    return false;
                };
                let is_dataless = found.flags.is_some_and(|flags| flags & SF_DATALESS != 0);

                let should_count = match link_file {
                    Some(file_key) => {
                        let claimed = ctx.inodes.claim(file_key);
                        if claimed {
                            scratch.claimed_inodes.push(file_key);
                        }
                        claimed
                    }
                    None => true,
                };

                if !should_count {
                    let m = Measure {
                        bytes: entry_bytes,
                        ..Measure::default()
                    };
                    dir_measure.add(m);
                    record_file_row_and_link(
                        path_seg.as_ref(),
                        &mut scratch.here_bytes,
                        &mut here_loaded,
                        &mut scratch.path_buf,
                        name_bytes,
                        visible,
                        kind_of(objtype),
                        executable,
                        m,
                        link_file,
                        false,
                        acc_id,
                        &mut scratch.staged_rows,
                        &mut scratch.staged_links,
                        &mut scratch.staged_linked_rows,
                    );
                    continue;
                }

                if is_dataless {
                    let m = Measure {
                        bytes: entry_bytes,
                        dataless: 1,
                        ..Measure::default()
                    };
                    dir_measure.add(m);
                    record_file_row_and_link(
                        path_seg.as_ref(),
                        &mut scratch.here_bytes,
                        &mut here_loaded,
                        &mut scratch.path_buf,
                        name_bytes,
                        visible,
                        kind_of(objtype),
                        executable,
                        m,
                        link_file,
                        true,
                        acc_id,
                        &mut scratch.staged_rows,
                        &mut scratch.staged_links,
                        &mut scratch.staged_linked_rows,
                    );
                    continue;
                }

                if data_len == 0 && found.accessmask.is_some_and(|mask| (mask & 0o444) == 0o444) {
                    let m = Measure {
                        bytes: entry_bytes,
                        ..Measure::default()
                    };
                    dir_measure.add(m);
                    record_file_row_and_link(
                        path_seg.as_ref(),
                        &mut scratch.here_bytes,
                        &mut here_loaded,
                        &mut scratch.path_buf,
                        name_bytes,
                        visible,
                        kind_of(objtype),
                        executable,
                        m,
                        link_file,
                        true,
                        acc_id,
                        &mut scratch.staged_rows,
                        &mut scratch.staged_links,
                        &mut scratch.staged_linked_rows,
                    );
                    continue;
                }

                if inline_files_counted < INLINE_FILE_LIMIT && data_len <= INLINE_FILE_MAX_BYTES {
                    inline_files_counted += 1;
                    ensure_line_buf(&mut scratch.line_buf);
                    let mut m = Measure {
                        bytes: entry_bytes,
                        ..Measure::default()
                    };
                    match dir.open_file(found.name) {
                        Ok(mut file) => {
                            match count_lines_in_with_buf(
                                &mut file,
                                Some(data_len),
                                &mut scratch.line_buf,
                            ) {
                                Some(lines) => m.lines = lines,
                                None => m.unreadable = 1,
                            }
                        }
                        Err(_) => m.unreadable = 1,
                    }
                    dir_measure.add(m);
                    record_file_row_and_link(
                        path_seg.as_ref(),
                        &mut scratch.here_bytes,
                        &mut here_loaded,
                        &mut scratch.path_buf,
                        name_bytes,
                        visible,
                        kind_of(objtype),
                        executable,
                        m,
                        link_file,
                        true,
                        acc_id,
                        &mut scratch.staged_rows,
                        &mut scratch.staged_links,
                        &mut scratch.staged_linked_rows,
                    );
                } else {
                    let name_start = scratch.deferred_file_names.len();
                    scratch.deferred_file_names.extend_from_slice(name_bytes);
                    scratch.deferred_files.push(PendingFile {
                        name_start,
                        name_len: name_bytes.len(),
                        size: data_len,
                        bytes: entry_bytes,
                        visible: visible.then_some((kind_of(objtype), executable)),
                        link_file,
                        link_counted: true,
                    });
                }
                continue;
            }

            let m = Measure {
                bytes: entry_bytes,
                ..Measure::default()
            };
            dir_measure.add(m);
            record_file_row_and_link(
                path_seg.as_ref(),
                &mut scratch.here_bytes,
                &mut here_loaded,
                &mut scratch.path_buf,
                name_bytes,
                visible,
                kind_of(objtype),
                executable,
                m,
                link_file,
                false,
                acc_id,
                &mut scratch.staged_rows,
                &mut scratch.staged_links,
                &mut scratch.staged_linked_rows,
            );
        }

        // Skip redundant EOF getattrlistbulk syscall when all expected entries fit with headroom.
        let used = scratch.batch_buf.len() - cursor.len();
        if expected_entries == Some(seen_entries) && used + 4096 <= scratch.batch_buf.len() {
            break;
        }
        if scratch.batch_buf.len() < FULL_BATCH_SIZE && used * 4 >= scratch.batch_buf.len() * 3 {
            scratch.batch_buf.resize(FULL_BATCH_SIZE, 0);
        }
    }

    scratch.local.total.add(dir_measure);
    scratch.local.add_to_acc(acc_id, dir_measure);

    if !scratch.staged_linked_rows.is_empty() {
        let mut visible_table = ctx.visible.lock().unwrap();
        for (link_idx, row) in scratch.staged_linked_rows.drain(..) {
            let row_id = visible_table.register_linked_row(row);
            scratch.staged_links[link_idx].row_id = row_id;
        }
    }
    scratch.local.rows.append(&mut scratch.staged_rows);
    scratch.local.links.append(&mut scratch.staged_links);

    // Fast tail-call path: single child directory and no deferred files -> open directly & drop parent!
    if scratch.child_dirs.len() == 1 && scratch.deferred_files.is_empty() {
        let child = &scratch.child_dirs[0];
        let name_bytes =
            &scratch.child_dir_names[child.name_start..child.name_start + child.name_len];
        scratch.cstr_buf.clear();
        scratch.cstr_buf.extend_from_slice(name_bytes);
        scratch.cstr_buf.push(0);
        let opened = CStr::from_bytes_with_nul(&scratch.cstr_buf)
            .map_err(|_| Errno::INVAL)
            .and_then(|cstr| dir.open_child(cstr));
        let child_path = PathSeg::new(path_seg.clone(), name_bytes);
        match opened {
            Ok(child_dir) => {
                local_dirs.push(DirTask {
                    source: DirSource::Open(child_dir),
                    path: child_path,
                    depth: child.depth,
                    acc_id,
                    own_bytes: child.own_bytes,
                    expected_entries: child.expected_entries,
                    need_fstat: child.need_fstat,
                    visible: child.visible,
                });
            }
            Err(_) => {
                record_unreadable_dir(
                    ctx,
                    child_path.as_ref(),
                    acc_id,
                    child.own_bytes,
                    child.visible,
                    scratch,
                );
            }
        }
        return true;
    }

    // Hold ONE parent FD permit shared across all queued children & deferred files of this dir.
    let need_parent_fd = !scratch.child_dirs.is_empty() || !scratch.deferred_files.is_empty();
    let shared_parent: Option<Arc<PermittedDir>> = if need_parent_fd {
        match owned_dir {
            Some(dir) if ctx.budget.try_acquire() => Some(Arc::new(PermittedDir {
                dir,
                budget: Arc::clone(&ctx.budget),
            })),
            _ => None,
        }
    } else {
        None
    };

    if !scratch.deferred_files.is_empty() {
        if path_seg.is_some()
            && !here_loaded
            && scratch
                .deferred_files
                .iter()
                .any(|f| f.visible.is_some() || f.link_file.is_some())
        {
            PathSeg::write_relative(path_seg.as_ref(), &mut scratch.here_bytes);
        }
        for file in scratch.deferred_files.drain(..) {
            let leaf_bytes =
                &scratch.deferred_file_names[file.name_start..file.name_start + file.name_len];
            let Ok(leaf_cstr) = CString::new(leaf_bytes) else {
                scratch.local.total.unreadable += 1;
                continue;
            };
            let source = if is_root {
                FileSource::Root(leaf_cstr)
            } else if let Some(parent) = &shared_parent {
                FileSource::Parent(Arc::clone(parent), leaf_cstr)
            } else {
                FileSource::RelPath(path_seg.clone(), leaf_cstr)
            };
            let visible = file.visible.map(|(kind, executable)| {
                build_rel_bytes(&scratch.here_bytes, leaf_bytes, &mut scratch.path_buf);
                VisibleFileMeta {
                    name: String::from_utf8_lossy(&scratch.path_buf).into_owned(),
                    kind,
                    executable,
                }
            });
            let link = file.link_file.map(|file_key| {
                build_rel_bytes(&scratch.here_bytes, leaf_bytes, &mut scratch.path_buf);
                LinkMeta {
                    file: file_key,
                    path: scratch.path_buf.clone(),
                    counted: file.link_counted,
                }
            });
            local_work.push(WorkItem::File(FileTask {
                source,
                size: file.size,
                bytes: file.bytes,
                acc_id,
                visible,
                link,
            }));
        }
    }

    if !scratch.child_dirs.is_empty() {
        for idx in 0..scratch.child_dirs.len() {
            let child = &scratch.child_dirs[idx];
            let name_bytes =
                &scratch.child_dir_names[child.name_start..child.name_start + child.name_len];
            let child_path = PathSeg::new(path_seg.clone(), name_bytes);
            let source = if child_path.is_none() {
                DirSource::RelPath
            } else if is_root {
                DirSource::FromRoot
            } else if let Some(parent) = &shared_parent {
                DirSource::FromParent(Arc::clone(parent))
            } else {
                DirSource::RelPath
            };

            local_dirs.push(DirTask {
                source,
                path: child_path,
                depth: child.depth,
                acc_id,
                own_bytes: child.own_bytes,
                expected_entries: child.expected_entries,
                need_fstat: child.need_fstat,
                visible: child.visible,
            });
        }
    }

    true
}

#[allow(clippy::too_many_arguments)]
fn record_file_row_and_link(
    path_seg: Option<&Arc<PathSeg>>,
    here_bytes: &mut Vec<u8>,
    here_loaded: &mut bool,
    path_buf: &mut Vec<u8>,
    name_bytes: &[u8],
    visible: bool,
    kind: RowKind,
    executable: bool,
    measure: Measure,
    link_file: Option<(u64, u64)>,
    counted_lines: bool,
    acc_id: u32,
    staged_rows: &mut Vec<Row>,
    staged_links: &mut Vec<Link>,
    staged_linked_rows: &mut Vec<(usize, Row)>,
) {
    if !visible && link_file.is_none() {
        return;
    }
    if path_seg.is_some() && !*here_loaded {
        PathSeg::write_relative(path_seg, here_bytes);
        *here_loaded = true;
    }
    build_rel_bytes(here_bytes, name_bytes, path_buf);

    if let Some(file_key) = link_file {
        let link_idx = staged_links.len();
        staged_links.push(Link {
            file: file_key,
            path: path_buf.clone(),
            bytes: measure.bytes,
            lines: measure.lines,
            counted_lines,
            row_id: NONE,
            acc_id,
        });
        if visible {
            staged_linked_rows.push((
                link_idx,
                Row {
                    name: String::from_utf8_lossy(path_buf).into_owned(),
                    kind,
                    executable,
                    measure,
                },
            ));
        }
    } else if visible {
        staged_rows.push(Row {
            name: String::from_utf8_lossy(path_buf).into_owned(),
            kind,
            executable,
            measure,
        });
    }
}

fn run_work_item(
    ctx: &Context<'_>,
    item: WorkItem,
    scratch: &mut WorkerScratch,
    local_work: &mut Vec<WorkItem>,
) {
    match item {
        WorkItem::File(task) => run_file_task(ctx, task, scratch, local_work),
        WorkItem::Chunk(chunk) => run_chunk_task(ctx, chunk, scratch),
    }
}

fn run_file_task(
    ctx: &Context<'_>,
    task: FileTask,
    scratch: &mut WorkerScratch,
    local_work: &mut Vec<WorkItem>,
) {
    let opened = match &task.source {
        FileSource::Parent(pdir, leaf) => pdir.dir.open_file(leaf),
        FileSource::Root(leaf) => ctx.root_dir.open_file(leaf),
        FileSource::RelPath(parent_seg, leaf) => {
            open_file_by_path(ctx, parent_seg.as_ref(), leaf, scratch)
        }
    };
    let mut file = match opened {
        Ok(file) => file,
        Err(_) => {
            finish_file_measure(
                ctx,
                Measure {
                    bytes: task.bytes,
                    unreadable: 1,
                    ..Measure::default()
                },
                task.acc_id,
                task.visible,
                task.link,
                scratch,
            );
            return;
        }
    };

    ensure_line_buf(&mut scratch.line_buf);

    if task.size >= LARGE_FILE_THRESHOLD {
        let head_target = (task.size as usize).min(BINARY_CHECK_LIMIT);
        let mut head_offset = 0usize;
        let mut head_lines = 0u64;
        while head_offset < head_target {
            let want = if head_offset == 0 {
                head_target.min(FIRST_READ_PROBE)
            } else {
                head_target - head_offset
            };
            let chunk = &mut scratch.line_buf[..want];
            let read = match std::io::Read::read(&mut file, chunk) {
                Ok(n) => n,
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => {
                    finish_file_measure(
                        ctx,
                        Measure {
                            bytes: task.bytes,
                            unreadable: 1,
                            ..Measure::default()
                        },
                        task.acc_id,
                        task.visible,
                        task.link,
                        scratch,
                    );
                    return;
                }
            };
            if read == 0 {
                finish_file_measure(
                    ctx,
                    Measure {
                        bytes: task.bytes,
                        lines: head_lines,
                        ..Measure::default()
                    },
                    task.acc_id,
                    task.visible,
                    task.link,
                    scratch,
                );
                return;
            }
            if memchr::memchr(0, &chunk[..read]).is_some() {
                finish_file_measure(
                    ctx,
                    Measure {
                        bytes: task.bytes,
                        lines: 0,
                        ..Measure::default()
                    },
                    task.acc_id,
                    task.visible,
                    task.link,
                    scratch,
                );
                return;
            }
            head_lines += count_newlines(&chunk[..read]);
            head_offset += read;
        }

        let start = head_offset as u64;
        if start < task.size {
            let num_chunks = (task.size - start).div_ceil(CHUNK_SIZE) as usize;
            let shared = Arc::new(LargeFileAcc {
                file,
                size: task.size,
                bytes: task.bytes,
                acc_id: task.acc_id,
                meta: Mutex::new(Some((task.visible, task.link))),
                lines: AtomicU64::new(head_lines),
                failed: AtomicBool::new(false),
                remaining: AtomicUsize::new(num_chunks),
            });
            for idx in 0..num_chunks {
                let offset = start + (idx as u64) * CHUNK_SIZE;
                let end = (offset + CHUNK_SIZE).min(shared.size);
                local_work.push(WorkItem::Chunk(ChunkTask {
                    shared: Arc::clone(&shared),
                    offset,
                    end,
                }));
            }
            return;
        }

        finish_file_measure(
            ctx,
            Measure {
                bytes: task.bytes,
                lines: head_lines,
                ..Measure::default()
            },
            task.acc_id,
            task.visible,
            task.link,
            scratch,
        );
        return;
    }

    let mut measure = Measure {
        bytes: task.bytes,
        ..Measure::default()
    };
    match count_lines_in_with_buf(&mut file, Some(task.size), &mut scratch.line_buf) {
        Some(lines) => measure.lines = lines,
        None => measure.unreadable = 1,
    }
    finish_file_measure(ctx, measure, task.acc_id, task.visible, task.link, scratch);
}

fn run_chunk_task(ctx: &Context<'_>, chunk: ChunkTask, scratch: &mut WorkerScratch) {
    ensure_line_buf(&mut scratch.line_buf);
    if !chunk.shared.failed.load(Ordering::Relaxed) {
        match scan_file_chunk(
            &chunk.shared.file,
            chunk.offset,
            chunk.end,
            &mut scratch.line_buf,
        ) {
            Some(lines) => {
                chunk.shared.lines.fetch_add(lines, Ordering::Relaxed);
            }
            None => {
                chunk.shared.failed.store(true, Ordering::Relaxed);
            }
        }
    }

    if chunk.shared.remaining.fetch_sub(1, Ordering::AcqRel) == 1 {
        let failed = chunk.shared.failed.load(Ordering::Acquire);
        let measure = if failed {
            Measure {
                bytes: chunk.shared.bytes,
                unreadable: 1,
                ..Measure::default()
            }
        } else {
            Measure {
                bytes: chunk.shared.bytes,
                lines: chunk.shared.lines.load(Ordering::Acquire),
                ..Measure::default()
            }
        };
        let (visible, link) = chunk
            .shared
            .meta
            .lock()
            .unwrap()
            .take()
            .unwrap_or((None, None));
        finish_file_measure(ctx, measure, chunk.shared.acc_id, visible, link, scratch);
    }
}

fn finish_file_measure(
    ctx: &Context<'_>,
    measure: Measure,
    acc_id: u32,
    visible: Option<VisibleFileMeta>,
    link: Option<LinkMeta>,
    scratch: &mut WorkerScratch,
) {
    scratch.local.total.add(measure);
    scratch.local.add_to_acc(acc_id, measure);
    if let Some(link) = link {
        let row_id = visible.map_or(NONE, |meta| {
            ctx.visible.lock().unwrap().register_linked_row(Row {
                name: meta.name,
                kind: meta.kind,
                executable: meta.executable,
                measure,
            })
        });
        scratch.local.links.push(Link {
            file: link.file,
            path: link.path,
            bytes: measure.bytes,
            lines: measure.lines,
            counted_lines: link.counted,
            row_id,
            acc_id,
        });
    } else if let Some(meta) = visible {
        scratch.local.rows.push(Row {
            name: meta.name,
            kind: meta.kind,
            executable: meta.executable,
            measure,
        });
    }
}

#[inline]
fn build_rel_bytes(here: &[u8], leaf: &[u8], out: &mut Vec<u8>) {
    out.clear();
    if !here.is_empty() {
        out.extend_from_slice(here);
        out.push(b'/');
    }
    out.extend_from_slice(leaf);
}

fn unclaim_all(inodes: &InodeClaims, claimed: &[(u64, u64)]) {
    for &file in claimed {
        inodes.unclaim(file);
    }
}

#[inline]
fn kind_of(objtype: u32) -> RowKind {
    match objtype {
        VDIR => RowKind::Directory,
        VLNK => RowKind::Link,
        VREG => RowKind::File,
        _ => RowKind::Other,
    }
}

#[cfg(test)]
#[path = "../tests/unit/bulk_tests.rs"]
mod tests;
