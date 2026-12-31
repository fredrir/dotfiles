#![forbid(unsafe_code)]

use std::sync::Mutex;

use rustc_hash::{FxHashMap, FxHashSet};

use crate::ignore::Ignore;

pub(crate) const NONE: u32 = u32::MAX;

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Measure {
    pub bytes: u64,
    pub lines: u64,
    pub unreadable: usize,
    pub dataless: usize,
}

impl Measure {
    #[inline]
    pub(crate) fn add(&mut self, other: Measure) {
        self.bytes += other.bytes;
        self.lines += other.lines;
        self.unreadable += other.unreadable;
        self.dataless += other.dataless;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum RowKind {
    Directory,
    File,
    Link,
    Other,
}

#[derive(Debug)]
pub(crate) struct Row {
    pub name: String,
    pub kind: RowKind,
    pub executable: bool,
    pub measure: Measure,
}

pub(crate) struct Options {
    pub lines: bool,
    pub all: bool,
    pub apparent: bool,
    pub display_depth: usize,
    pub ignore: Ignore,
    pub device: Option<u64>,
    pub need_exec: bool,
}

impl Default for Options {
    fn default() -> Options {
        Options {
            lines: false,
            all: false,
            apparent: false,
            display_depth: 0,
            ignore: Ignore::default(),
            device: None,
            need_exec: true,
        }
    }
}

impl Options {
    #[inline]
    pub(crate) fn skips_device(&self, device: u64) -> bool {
        self.device.is_some_and(|target| target != device)
    }
}

#[derive(Debug)]
pub(crate) struct Link {
    pub file: (u64, u64),
    pub path: Vec<u8>,
    pub bytes: u64,
    pub lines: u64,
    pub counted_lines: bool,
    pub row_id: u32,
    pub acc_id: u32,
}

#[derive(Default)]
pub(crate) struct Walked {
    pub measure: Measure,
    pub rows: Vec<Row>,
}

pub(crate) struct DirAcc {
    pub parent_acc: u32,
    pub row_idx: u32,
    pub measure: Measure,
}

#[derive(Default)]
pub(crate) struct VisibleTable {
    pub dir_accs: Vec<DirAcc>,
    pub dir_rows: Vec<Row>,
    pub linked_rows: Vec<Row>,
}

impl VisibleTable {
    pub(crate) fn register_dir(&mut self, parent_acc: u32, name: String) -> u32 {
        let row_idx = self.dir_rows.len() as u32;
        let acc_id = self.dir_accs.len() as u32;
        self.dir_rows.push(Row {
            name,
            kind: RowKind::Directory,
            executable: false,
            measure: Measure::default(),
        });
        self.dir_accs.push(DirAcc {
            parent_acc,
            row_idx,
            measure: Measure::default(),
        });
        acc_id
    }

    pub(crate) fn register_linked_row(&mut self, row: Row) -> u32 {
        let id = self.linked_rows.len() as u32;
        self.linked_rows.push(row);
        id
    }
}

const INODE_SHARDS: usize = 32;

pub(crate) struct InodeClaims {
    shards: [Mutex<FxHashSet<(u64, u64)>>; INODE_SHARDS],
}

impl InodeClaims {
    pub(crate) fn new() -> InodeClaims {
        InodeClaims {
            shards: std::array::from_fn(|_| Mutex::new(FxHashSet::default())),
        }
    }

    #[inline]
    pub(crate) fn claim(&self, file: (u64, u64)) -> bool {
        let hash = file.0.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ file.1;
        let shard = ((hash >> 32) ^ hash) as usize & (INODE_SHARDS - 1);
        let mut set = self.shards[shard].lock().unwrap();
        set.insert(file)
    }

    #[cfg(target_vendor = "apple")]
    pub(crate) fn unclaim(&self, file: (u64, u64)) {
        let hash = file.0.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ file.1;
        let shard = ((hash >> 32) ^ hash) as usize & (INODE_SHARDS - 1);
        let mut set = self.shards[shard].lock().unwrap();
        set.remove(&file);
    }
}

#[derive(Default)]
pub(crate) struct WorkerLocal {
    pub total: Measure,
    pub rows: Vec<Row>,
    pub links: Vec<Link>,
    pub acc_deltas: Vec<(u32, Measure)>,
    last_acc: Option<(u32, Measure)>,
}

impl WorkerLocal {
    #[inline]
    pub(crate) fn add_to_acc(&mut self, acc_id: u32, measure: Measure) {
        if acc_id == NONE {
            return;
        }
        match &mut self.last_acc {
            Some((id, acc)) if *id == acc_id => acc.add(measure),
            slot => {
                if let Some(prev) = slot.replace((acc_id, measure)) {
                    self.acc_deltas.push(prev);
                }
            }
        }
    }

    pub(crate) fn flush_acc(&mut self) {
        if let Some(prev) = self.last_acc.take() {
            self.acc_deltas.push(prev);
        }
    }
}

pub(crate) fn finalize_walk(mut visible: VisibleTable, mut locals: Vec<WorkerLocal>) -> Walked {
    let mut total = Measure::default();
    let mut extra_rows = 0usize;
    let mut total_links = 0usize;

    for local in &mut locals {
        local.flush_acc();
        total.add(local.total);
        extra_rows += local.rows.len();
        total_links += local.links.len();
        for &(acc_id, delta) in &local.acc_deltas {
            visible.dir_accs[acc_id as usize].measure.add(delta);
        }
    }

    if total_links > 0 {
        let mut links = Vec::with_capacity(total_links);
        for local in &mut locals {
            links.append(&mut local.links);
        }
        dedupe_links(
            &mut total,
            &mut visible.dir_accs,
            &mut visible.linked_rows,
            links,
        );
    }

    for id in (0..visible.dir_accs.len()).rev() {
        let measure = visible.dir_accs[id].measure;
        let row_idx = visible.dir_accs[id].row_idx as usize;
        visible.dir_rows[row_idx].measure = measure;
        let parent = visible.dir_accs[id].parent_acc;
        if parent != NONE {
            visible.dir_accs[parent as usize].measure.add(measure);
        }
    }

    let mut rows =
        Vec::with_capacity(visible.dir_rows.len() + visible.linked_rows.len() + extra_rows);
    rows.append(&mut visible.dir_rows);
    rows.append(&mut visible.linked_rows);
    for mut local in locals {
        rows.append(&mut local.rows);
    }

    Walked {
        measure: total,
        rows,
    }
}

fn dedupe_links(
    total: &mut Measure,
    dir_accs: &mut [DirAcc],
    linked_rows: &mut [Row],
    mut links: Vec<Link>,
) {
    if links.len() <= 1 {
        return;
    }

    let mut counts: FxHashMap<(u64, u64), u32> = FxHashMap::default();
    let mut has_dupes = false;
    for link in &links {
        let count = counts.entry(link.file).or_insert(0);
        *count += 1;
        if *count == 2 {
            has_dupes = true;
        }
    }
    if !has_dupes {
        return;
    }

    links.retain(|link| counts.get(&link.file).copied().unwrap_or(0) > 1);
    links.sort_unstable_by(|a, b| a.file.cmp(&b.file).then_with(|| a.path.cmp(&b.path)));

    let mut start = 0usize;
    while start < links.len() {
        let file = links[start].file;
        let mut end = start + 1;
        while end < links.len() && links[end].file == file {
            end += 1;
        }
        let group = &links[start..end];
        let winner = &group[0];

        for repeat in &group[1..] {
            total.bytes = total.bytes.saturating_sub(repeat.bytes);
            if repeat.row_id != NONE {
                let row = &mut linked_rows[repeat.row_id as usize];
                row.measure.bytes = row.measure.bytes.saturating_sub(repeat.bytes);
            }
            if repeat.acc_id != NONE {
                let acc = &mut dir_accs[repeat.acc_id as usize];
                acc.measure.bytes = acc.measure.bytes.saturating_sub(repeat.bytes);
            }
        }

        let mut total_group_lines = 0u64;
        let mut winner_lines = 0u64;
        let mut counted_count = 0usize;
        for link in group {
            if link.counted_lines {
                counted_count += 1;
                if counted_count == 1 {
                    winner_lines = link.lines;
                }
                total_group_lines += link.lines;
            }
        }

        if total_group_lines > 0 {
            if counted_count > 1 {
                let extra_lines = total_group_lines.saturating_sub(winner_lines);
                total.lines = total.lines.saturating_sub(extra_lines);
            }

            if !winner.counted_lines {
                if winner.row_id != NONE {
                    linked_rows[winner.row_id as usize].measure.lines += winner_lines;
                }
                if winner.acc_id != NONE {
                    dir_accs[winner.acc_id as usize].measure.lines += winner_lines;
                }
                for link in &group[1..] {
                    if link.counted_lines {
                        if link.row_id != NONE {
                            let row = &mut linked_rows[link.row_id as usize];
                            row.measure.lines = row.measure.lines.saturating_sub(link.lines);
                        }
                        if link.acc_id != NONE {
                            let acc = &mut dir_accs[link.acc_id as usize];
                            acc.measure.lines = acc.measure.lines.saturating_sub(link.lines);
                        }
                    }
                }
            } else {
                for link in &group[1..] {
                    if link.counted_lines {
                        if link.row_id != NONE {
                            let row = &mut linked_rows[link.row_id as usize];
                            row.measure.lines = row.measure.lines.saturating_sub(link.lines);
                        }
                        if link.acc_id != NONE {
                            let acc = &mut dir_accs[link.acc_id as usize];
                            acc.measure.lines = acc.measure.lines.saturating_sub(link.lines);
                        }
                    }
                }
            }
        }

        start = end;
    }
}

pub(crate) fn sort_rows(rows: &mut [Row], lines: bool) {
    rows.sort_unstable_by(|a, b| {
        let metric = |row: &Row| {
            if lines {
                row.measure.lines
            } else {
                row.measure.bytes
            }
        };
        metric(a).cmp(&metric(b)).then_with(|| a.name.cmp(&b.name))
    });
}
