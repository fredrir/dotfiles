#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Condvar, Mutex};

use workstation::path;

use crate::lines::{
    LINE_BUF_SIZE, count_lines_in_with_buf, is_dataless_metadata, open_regular_nofollow,
};
use crate::tree::{
    InodeClaims, Link, Measure, NONE, Options, Row, RowKind, VisibleTable, Walked, WorkerLocal,
    finalize_walk,
};

const DEFAULT_THREADS: usize = 8;
const SMALL_DIR_BUDGET: usize = 4;

fn target_threads() -> usize {
    if let Ok(raw) = std::env::var("SIZE_THREADS")
        && let Ok(parsed) = raw.parse::<usize>()
        && parsed > 0
    {
        return parsed.min(32);
    }
    std::thread::available_parallelism()
        .map_or(DEFAULT_THREADS, |cores| cores.get().min(DEFAULT_THREADS))
        .max(1)
}

#[cfg(unix)]
pub(crate) fn is_executable(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::PermissionsExt;
    !metadata.is_dir() && metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
pub(crate) fn is_executable(_metadata: &fs::Metadata) -> bool {
    false
}

#[cfg(unix)]
pub(crate) fn nlink(metadata: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::nlink(metadata)
}

#[cfg(unix)]
pub(crate) fn file_id(metadata: &fs::Metadata) -> (u64, u64) {
    use std::os::unix::fs::MetadataExt;
    (metadata.dev(), metadata.ino())
}

#[cfg(unix)]
pub(crate) fn device(metadata: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::dev(metadata)
}

#[cfg(not(unix))]
pub(crate) fn nlink(_metadata: &fs::Metadata) -> u64 {
    1
}

#[cfg(not(unix))]
pub(crate) fn file_id(_metadata: &fs::Metadata) -> (u64, u64) {
    (0, 0)
}

#[cfg(not(unix))]
pub(crate) fn device(_metadata: &fs::Metadata) -> u64 {
    0
}

pub(crate) fn kind_of(metadata: &fs::Metadata) -> RowKind {
    if metadata.is_dir() {
        RowKind::Directory
    } else if metadata.is_symlink() {
        RowKind::Link
    } else if metadata.is_file() {
        RowKind::File
    } else {
        RowKind::Other
    }
}

#[cfg(unix)]
pub(crate) fn allocated(metadata: &fs::Metadata) -> u64 {
    std::os::unix::fs::MetadataExt::blocks(metadata) * 512
}

#[cfg(not(unix))]
pub(crate) fn allocated(metadata: &fs::Metadata) -> u64 {
    metadata.len()
}

pub(crate) fn directory_bytes(metadata: &fs::Metadata, options: &Options) -> u64 {
    if options.apparent {
        0
    } else {
        allocated(metadata)
    }
}

pub(crate) fn measure_file_target(
    path: &Path,
    metadata: &fs::Metadata,
    options: &Options,
) -> Measure {
    let mut measure = Measure {
        bytes: if options.apparent {
            metadata.len()
        } else {
            allocated(metadata)
        },
        ..Measure::default()
    };
    if options.lines && metadata.is_file() {
        if is_dataless_metadata(metadata) {
            measure.dataless = 1;
        } else {
            match crate::lines::count_lines_path(path, Some(metadata.len()), true) {
                Some(lines) => measure.lines = lines,
                None => measure.unreadable = 1,
            }
        }
    }
    measure
}

struct DirTask {
    full: PathBuf,
    relative: PathBuf,
    depth: usize,
    acc_id: u32,
}

struct SharedQueue {
    dirs: Vec<DirTask>,
    waiting: usize,
    done: bool,
}

struct Context<'a> {
    options: &'a Options,
    visible: Mutex<VisibleTable>,
    inodes: InodeClaims,
    queue: Mutex<SharedQueue>,
    wake: Condvar,
    idle_hint: AtomicUsize,
}

pub(crate) fn walk_directory(options: &Options, target: &Path) -> Walked {
    let ctx = Context {
        options,
        visible: Mutex::new(VisibleTable::default()),
        inodes: InodeClaims::new(),
        queue: Mutex::new(SharedQueue {
            dirs: Vec::new(),
            waiting: 0,
            done: false,
        }),
        wake: Condvar::new(),
        idle_hint: AtomicUsize::new(0),
    };

    let mut local = WorkerLocal::default();
    let mut line_buf = if options.lines {
        vec![0u8; LINE_BUF_SIZE]
    } else {
        Vec::new()
    };
    let mut local_dirs: Vec<DirTask> = Vec::new();

    process_dir(
        &ctx,
        DirTask {
            full: target.to_path_buf(),
            relative: PathBuf::new(),
            depth: 0,
            acc_id: NONE,
        },
        &mut local,
        &mut line_buf,
        &mut local_dirs,
    );

    let mut processed = 1usize;
    while processed < SMALL_DIR_BUDGET && local_dirs.len() <= 2 && !local_dirs.is_empty() {
        let task = local_dirs.pop().unwrap();
        process_dir(&ctx, task, &mut local, &mut line_buf, &mut local_dirs);
        processed += 1;
    }

    if local_dirs.is_empty() {
        let visible = ctx.visible.into_inner().unwrap();
        return finalize_walk(visible, vec![local]);
    }

    let num_threads = target_threads();
    if num_threads <= 1 {
        while let Some(task) = local_dirs.pop() {
            process_dir(&ctx, task, &mut local, &mut line_buf, &mut local_dirs);
        }
        let visible = ctx.visible.into_inner().unwrap();
        return finalize_walk(visible, vec![local]);
    }

    {
        let mut q = ctx.queue.lock().unwrap();
        q.dirs.append(&mut local_dirs);
    }

    let mut locals = Vec::with_capacity(num_threads);
    std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(num_threads - 1);
        for _ in 1..num_threads {
            handles.push(scope.spawn(|| {
                let mut helper_local = WorkerLocal::default();
                let mut helper_buf = if options.lines {
                    vec![0u8; LINE_BUF_SIZE]
                } else {
                    Vec::new()
                };
                worker_loop(&ctx, num_threads, &mut helper_local, &mut helper_buf);
                helper_local
            }));
        }

        worker_loop(&ctx, num_threads, &mut local, &mut line_buf);
        locals.push(local);

        for handle in handles {
            locals.push(handle.join().unwrap());
        }
    });

    let visible = ctx.visible.into_inner().unwrap();
    finalize_walk(visible, locals)
}

fn worker_loop(
    ctx: &Context<'_>,
    num_threads: usize,
    local: &mut WorkerLocal,
    line_buf: &mut [u8],
) {
    let mut local_dirs: Vec<DirTask> = Vec::with_capacity(32);

    loop {
        if let Some(task) = local_dirs.pop() {
            if !local_dirs.is_empty()
                && (ctx.idle_hint.load(Ordering::Relaxed) > 0 || local_dirs.len() >= 16)
            {
                let share = (local_dirs.len() / 2).clamp(1, 16);
                let split = local_dirs.len() - share;
                let mut q = ctx.queue.lock().unwrap();
                q.dirs.extend(local_dirs.drain(split..));
                ctx.wake.notify_all();
            }
            process_dir(ctx, task, local, line_buf, &mut local_dirs);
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

fn process_dir(
    ctx: &Context<'_>,
    task: DirTask,
    local: &mut WorkerLocal,
    line_buf: &mut [u8],
    local_dirs: &mut Vec<DirTask>,
) {
    let options = ctx.options;
    let Ok(entries) = fs::read_dir(&task.full) else {
        let m = Measure {
            unreadable: 1,
            ..Measure::default()
        };
        local.total.add(m);
        local.add_to_acc(task.acc_id, m);
        return;
    };

    let has_ignore = !options.ignore.is_empty();
    let wants_paths = options.ignore.wants_paths();
    let can_show = task.depth < options.display_depth;

    let mut dir_measure = Measure::default();
    let mut subdirs: Vec<(PathBuf, PathBuf, usize, u32)> = Vec::new();
    let mut path_bytes: Vec<u8> = Vec::new();
    let here_bytes = task.relative.as_os_str().as_encoded_bytes();

    for entry in entries {
        let Ok(entry) = entry else {
            dir_measure.unreadable += 1;
            continue;
        };
        let file_name = entry.file_name();
        let name_bytes = file_name.as_encoded_bytes();

        if has_ignore {
            if options.ignore.skips_name_bytes(name_bytes) {
                continue;
            }
            if wants_paths {
                build_rel(here_bytes, name_bytes, &mut path_bytes);
                if options.ignore.skips_path_bytes(&path_bytes) {
                    continue;
                }
            }
        }

        let Ok(metadata) = entry.metadata() else {
            dir_measure.unreadable += 1;
            continue;
        };
        if options.skips_device(device(&metadata)) {
            continue;
        }

        let visible = can_show && (options.all || !path::hidden(&file_name));

        if metadata.is_dir() {
            let child_relative = task.relative.join(&file_name);
            let child_full = entry.path();
            let child_depth = if visible {
                task.depth + 1
            } else {
                options.display_depth
            };
            let own = Measure {
                bytes: directory_bytes(&metadata, options),
                ..Measure::default()
            };
            let child_acc = if visible {
                let row_name = child_relative.to_string_lossy().into_owned();
                let acc = ctx
                    .visible
                    .lock()
                    .unwrap()
                    .register_dir(task.acc_id, row_name);
                if own.bytes > 0 {
                    local.total.add(own);
                    local.add_to_acc(acc, own);
                }
                acc
            } else {
                dir_measure.add(own);
                task.acc_id
            };
            subdirs.push((child_full, child_relative, child_depth, child_acc));
            continue;
        }

        let is_hardlink = nlink(&metadata) > 1;
        let file_key = is_hardlink.then(|| file_id(&metadata));

        let mut measure = Measure {
            bytes: if options.apparent {
                metadata.len()
            } else {
                allocated(&metadata)
            },
            ..Measure::default()
        };
        let mut counted_lines = false;

        if options.lines && metadata.is_file() {
            let should_count = match file_key {
                Some(key) => ctx.inodes.claim(key),
                None => true,
            };
            if should_count {
                counted_lines = true;
                if is_dataless_metadata(&metadata) {
                    measure.dataless = 1;
                } else {
                    match open_regular_nofollow(&entry.path())
                        .ok()
                        .and_then(|mut file| {
                            count_lines_in_with_buf(&mut file, Some(metadata.len()), line_buf)
                        }) {
                        Some(lines) => measure.lines = lines,
                        None => measure.unreadable = 1,
                    }
                }
            }
        }

        dir_measure.add(measure);

        if let Some(key) = file_key {
            build_rel(here_bytes, name_bytes, &mut path_bytes);
            let row_id = if visible {
                let row = Row {
                    name: String::from_utf8_lossy(&path_bytes).into_owned(),
                    kind: kind_of(&metadata),
                    executable: options.need_exec && is_executable(&metadata),
                    measure,
                };
                ctx.visible.lock().unwrap().register_linked_row(row)
            } else {
                NONE
            };
            local.links.push(Link {
                file: key,
                path: path_bytes.clone(),
                bytes: measure.bytes,
                lines: measure.lines,
                counted_lines,
                row_id,
                acc_id: task.acc_id,
            });
        } else if visible {
            build_rel(here_bytes, name_bytes, &mut path_bytes);
            local.rows.push(Row {
                name: String::from_utf8_lossy(&path_bytes).into_owned(),
                kind: kind_of(&metadata),
                executable: options.need_exec && is_executable(&metadata),
                measure,
            });
        }
    }

    local.total.add(dir_measure);
    local.add_to_acc(task.acc_id, dir_measure);

    for (full, relative, depth, acc_id) in subdirs {
        local_dirs.push(DirTask {
            full,
            relative,
            depth,
            acc_id,
        });
    }
}

#[cfg(target_vendor = "apple")]
#[allow(clippy::too_many_arguments)]
pub(crate) fn walk_subtree_into(
    options: &Options,
    full: &Path,
    relative: &Path,
    depth: usize,
    acc_id: u32,
    inodes: &InodeClaims,
    visible_table: &mut VisibleTable,
    local: &mut WorkerLocal,
    line_buf: &mut [u8],
) {
    let mut stack = vec![(full.to_path_buf(), relative.to_path_buf(), depth, acc_id)];
    let mut path_bytes = Vec::new();
    let has_ignore = !options.ignore.is_empty();
    let wants_paths = options.ignore.wants_paths();

    while let Some((cur_full, cur_rel, cur_depth, cur_acc)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&cur_full) else {
            let m = Measure {
                unreadable: 1,
                ..Measure::default()
            };
            local.total.add(m);
            local.add_to_acc(cur_acc, m);
            continue;
        };

        let can_show = cur_depth < options.display_depth;
        let here_bytes = cur_rel.as_os_str().as_encoded_bytes();
        let mut dir_measure = Measure::default();

        for entry in entries {
            let Ok(entry) = entry else {
                dir_measure.unreadable += 1;
                continue;
            };
            let file_name = entry.file_name();
            let name_bytes = file_name.as_encoded_bytes();
            if has_ignore {
                if options.ignore.skips_name_bytes(name_bytes) {
                    continue;
                }
                if wants_paths {
                    build_rel(here_bytes, name_bytes, &mut path_bytes);
                    if options.ignore.skips_path_bytes(&path_bytes) {
                        continue;
                    }
                }
            }
            let Ok(metadata) = entry.metadata() else {
                dir_measure.unreadable += 1;
                continue;
            };
            if options.skips_device(device(&metadata)) {
                continue;
            }
            let visible = can_show && (options.all || !path::hidden(&file_name));
            if metadata.is_dir() {
                let child_rel = cur_rel.join(&file_name);
                let child_full = entry.path();
                let child_depth = if visible {
                    cur_depth + 1
                } else {
                    options.display_depth
                };
                let own = Measure {
                    bytes: directory_bytes(&metadata, options),
                    ..Measure::default()
                };
                let child_acc = if visible {
                    let acc = visible_table
                        .register_dir(cur_acc, child_rel.to_string_lossy().into_owned());
                    if own.bytes > 0 {
                        local.total.add(own);
                        local.add_to_acc(acc, own);
                    }
                    acc
                } else {
                    dir_measure.add(own);
                    cur_acc
                };
                stack.push((child_full, child_rel, child_depth, child_acc));
                continue;
            }

            let is_hardlink = nlink(&metadata) > 1;
            let file_key = is_hardlink.then(|| file_id(&metadata));
            let mut measure = Measure {
                bytes: if options.apparent {
                    metadata.len()
                } else {
                    allocated(&metadata)
                },
                ..Measure::default()
            };
            let mut counted_lines = false;
            if options.lines && metadata.is_file() {
                let should_count = match file_key {
                    Some(key) => inodes.claim(key),
                    None => true,
                };
                if should_count {
                    counted_lines = true;
                    if is_dataless_metadata(&metadata) {
                        measure.dataless = 1;
                    } else {
                        match open_regular_nofollow(&entry.path())
                            .ok()
                            .and_then(|mut file| {
                                count_lines_in_with_buf(&mut file, Some(metadata.len()), line_buf)
                            }) {
                            Some(lines) => measure.lines = lines,
                            None => measure.unreadable = 1,
                        }
                    }
                }
            }

            dir_measure.add(measure);
            if let Some(key) = file_key {
                build_rel(here_bytes, name_bytes, &mut path_bytes);
                let row_id = if visible {
                    visible_table.register_linked_row(Row {
                        name: String::from_utf8_lossy(&path_bytes).into_owned(),
                        kind: kind_of(&metadata),
                        executable: options.need_exec && is_executable(&metadata),
                        measure,
                    })
                } else {
                    NONE
                };
                local.links.push(Link {
                    file: key,
                    path: path_bytes.clone(),
                    bytes: measure.bytes,
                    lines: measure.lines,
                    counted_lines,
                    row_id,
                    acc_id: cur_acc,
                });
            } else if visible {
                build_rel(here_bytes, name_bytes, &mut path_bytes);
                local.rows.push(Row {
                    name: String::from_utf8_lossy(&path_bytes).into_owned(),
                    kind: kind_of(&metadata),
                    executable: options.need_exec && is_executable(&metadata),
                    measure,
                });
            }
        }

        local.total.add(dir_measure);
        local.add_to_acc(cur_acc, dir_measure);
    }
}

#[inline]
fn build_rel(here: &[u8], leaf: &[u8], out: &mut Vec<u8>) {
    out.clear();
    if !here.is_empty() {
        out.extend_from_slice(here);
        out.push(b'/');
    }
    out.extend_from_slice(leaf);
}
