//! Git working-tree changes for the Changes tab prototype.
//!
//! Everything here is presentation-free: run git, parse its NUL-separated
//! output, and turn two file versions into side-by-side diff rows in the
//! shape `delta --side-by-side` presents. No new dependencies: the line diff
//! is a bounded LCS after common prefix/suffix trimming, with a replace-block
//! fallback for middles too large to table.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Tiles kept in one snapshot; the rest are counted, not shown.
const MAX_FILES: usize = 300;
/// Per-side byte cap for a diff; larger files are reported, not loaded.
const MAX_DIFF_BYTES: u64 = 1_048_576;
/// LCS table cell cap (about 1400x1400 lines of changed middle).
const MAX_LCS_CELLS: usize = 2_000_000;
/// Unchanged lines kept around each change, like `git diff -U3`.
const CONTEXT: usize = 3;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ChangedFile {
    /// Repo-relative path with forward slashes, as git reports it.
    pub(crate) path: String,
    /// Original path for a rename/copy.
    pub(crate) old_path: Option<String>,
    /// Porcelain index (staged) status code.
    pub(crate) index: char,
    /// Porcelain worktree (unstaged) status code.
    pub(crate) worktree: char,
    pub(crate) additions: Option<u32>,
    pub(crate) deletions: Option<u32>,
    pub(crate) binary: bool,
    /// Working-tree size, for the larger tile sizes. None when deleted.
    pub(crate) size_bytes: Option<u64>,
    /// Working-tree modification time, for tile info and pop ordering.
    pub(crate) modified: Option<std::time::SystemTime>,
}

impl ChangedFile {
    pub(crate) fn untracked(&self) -> bool {
        self.index == '?'
    }

    /// Newly created: untracked, or staged as an addition.
    pub(crate) fn is_new(&self) -> bool {
        self.untracked() || self.index == 'A'
    }

    pub(crate) fn deleted(&self) -> bool {
        self.index == 'D' || self.worktree == 'D'
    }

    pub(crate) fn file_name(&self) -> &str {
        self.path.rsplit('/').next().unwrap_or(&self.path)
    }

    pub(crate) fn dir(&self) -> &str {
        match self.path.rfind('/') {
            Some(at) => &self.path[..at + 1],
            None => "",
        }
    }

    pub(crate) fn status_label(&self) -> &'static str {
        if self.untracked() {
            return "untracked";
        }
        if self.index == 'U' || self.worktree == 'U' {
            return "conflict";
        }
        if self.deleted() {
            return "deleted";
        }
        if self.old_path.is_some() {
            return "renamed";
        }
        match (self.index, self.worktree) {
            ('A', _) => "added",
            (' ', _) => "modified",
            (_, ' ') => "staged",
            _ => "staged+modified",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct RepoSnapshot {
    pub(crate) root: PathBuf,
    pub(crate) branch: Option<String>,
    pub(crate) files: Vec<ChangedFile>,
    /// Files beyond [`MAX_FILES`] that were counted but not kept.
    pub(crate) truncated: usize,
    /// Why there is no snapshot (not a repo, git missing, ...).
    pub(crate) error: Option<String>,
}

fn git(start: &Path, args: &[&str]) -> Result<Vec<u8>, String> {
    let mut command = Command::new("git");
    command
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(start)
        .args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::CREATE_NO_WINDOW;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            "git not found in PATH".to_owned()
        } else {
            format!("could not run git: {error}")
        }
    })?;
    if output.status.success() {
        Ok(output.stdout)
    } else {
        Err(String::from_utf8_lossy(&output.stderr).trim().to_owned())
    }
}

/// One poll of the repository containing `start` (or `start` itself).
/// Never panics on a missing repo or missing git; the error rides along.
pub(crate) fn snapshot_repo(start: &Path) -> RepoSnapshot {
    let root = match git(start, &["rev-parse", "--show-toplevel"]) {
        Ok(out) => PathBuf::from(String::from_utf8_lossy(&out).trim()),
        Err(error) => {
            return RepoSnapshot {
                root: start.to_path_buf(),
                error: Some(if error.is_empty() {
                    format!("not a git repository: {}", start.display())
                } else {
                    error
                }),
                ..RepoSnapshot::default()
            };
        }
    };
    let branch = git(&root, &["symbolic-ref", "--short", "-q", "HEAD"])
        .ok()
        .map(|out| String::from_utf8_lossy(&out).trim().to_owned())
        .filter(|branch| !branch.is_empty())
        .or_else(|| {
            git(&root, &["rev-parse", "--short", "HEAD"])
                .ok()
                .map(|out| format!("detached @ {}", String::from_utf8_lossy(&out).trim()))
        });
    let mut files = match git(
        &root,
        &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
    ) {
        Ok(out) => parse_porcelain_z(&out),
        Err(error) => {
            return RepoSnapshot {
                root,
                branch,
                error: Some(error),
                ..RepoSnapshot::default()
            };
        }
    };
    // Line counts against HEAD cover staged and unstaged changes together.
    // A repo with no HEAD yet simply has no counts.
    if let Ok(out) = git(&root, &["diff", "HEAD", "--numstat", "-z"]) {
        let counts = parse_numstat_z(&out);
        for file in &mut files {
            if let Some(&(additions, deletions)) = counts.get(&file.path) {
                file.additions = additions;
                file.deletions = deletions;
                file.binary = additions.is_none() && deletions.is_none();
            }
        }
    }
    for file in &mut files {
        if let Ok(meta) = std::fs::metadata(root.join(&file.path)) {
            file.size_bytes = Some(meta.len());
            file.modified = meta.modified().ok();
        }
    }
    // Most recently touched first, so a fresh edit pops to the front of the
    // panel. Deleted files have no mtime and sink below existing ones.
    files.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    let truncated = files.len().saturating_sub(MAX_FILES);
    files.truncate(MAX_FILES);
    RepoSnapshot {
        root,
        branch,
        files,
        truncated,
        error: None,
    }
}

/// Parse `git status --porcelain=v1 -z`. Rename/copy entries carry the
/// original path as the following NUL-separated field.
pub(crate) fn parse_porcelain_z(out: &[u8]) -> Vec<ChangedFile> {
    let mut files = Vec::new();
    let mut fields = out.split(|&byte| byte == 0).filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        if field.len() < 4 {
            continue;
        }
        let index = field[0] as char;
        let worktree = field[1] as char;
        let path = String::from_utf8_lossy(&field[3..]).into_owned();
        let old_path = if matches!(index, 'R' | 'C') || matches!(worktree, 'R' | 'C') {
            fields
                .next()
                .map(|orig| String::from_utf8_lossy(orig).into_owned())
        } else {
            None
        };
        files.push(ChangedFile {
            path,
            old_path,
            index,
            worktree,
            ..ChangedFile::default()
        });
    }
    files
}

/// Parse `git diff --numstat -z`: `added<TAB>deleted<TAB>path`, with `-` for
/// binary files and an empty path field followed by old/new for renames.
pub(crate) fn parse_numstat_z(out: &[u8]) -> HashMap<String, (Option<u32>, Option<u32>)> {
    let mut counts = HashMap::new();
    let mut fields = out.split(|&byte| byte == 0).filter(|f| !f.is_empty());
    while let Some(field) = fields.next() {
        let text = String::from_utf8_lossy(field);
        let mut parts = text.splitn(3, '\t');
        let (Some(added), Some(deleted), Some(path)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let parse = |value: &str| value.parse::<u32>().ok();
        let path = if path.is_empty() {
            // Rename: the next two fields are the old and new paths.
            let _old = fields.next();
            match fields.next() {
                Some(new) => String::from_utf8_lossy(new).into_owned(),
                None => continue,
            }
        } else {
            path.to_owned()
        };
        counts.insert(path, (parse(added), parse(deleted)));
    }
    counts
}

/// Extension used by the tree view filter, lowercased, without the dot.
/// Extensionless files and dotfiles map to the empty string.
pub(crate) fn extension_of(path: &str) -> String {
    let name = path.rsplit('/').next().unwrap_or(path);
    match name.rfind('.') {
        Some(at) if at > 0 => name[at + 1..].to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Every file git knows about (tracked plus untracked, ignored excluded),
/// repo-relative. Capped so a huge repo cannot flood the panel.
pub(crate) fn repo_files(root: &Path) -> Vec<String> {
    let Ok(out) = git(
        root,
        &[
            "ls-files",
            "--cached",
            "--others",
            "--exclude-standard",
            "-z",
        ],
    ) else {
        return Vec::new();
    };
    out.split(|&byte| byte == 0)
        .filter(|field| !field.is_empty())
        .take(20_000)
        .map(|field| String::from_utf8_lossy(field).into_owned())
        .collect()
}

/// Count lines the way `dsa --lines` reports them. None for binary or
/// oversized files, where a count would be meaningless or expensive.
pub(crate) fn count_lines(path: &Path) -> Option<u32> {
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() > MAX_DIFF_BYTES {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    if bytes.iter().take(8192).any(|&byte| byte == 0) {
        return None;
    }
    if bytes.is_empty() {
        return Some(0);
    }
    let newlines = bytes.iter().filter(|&&byte| byte == b'\n').count();
    Some((newlines + usize::from(!bytes.ends_with(b"\n"))) as u32)
}

/// One file in the tree view: a modified file (index into the snapshot) or
/// an unmodified same-extension neighbour.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TreeFile {
    pub(crate) path: String,
    pub(crate) modified: Option<usize>,
    pub(crate) lines: Option<u32>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TreeNode {
    pub(crate) name: String,
    pub(crate) dirs: Vec<TreeNode>,
    pub(crate) files: Vec<TreeFile>,
}

impl TreeNode {
    fn insert(&mut self, parts: &[&str], file: TreeFile) {
        if parts.len() == 1 {
            self.files.push(file);
            return;
        }
        let dir = parts[0];
        let at = match self.dirs.iter().position(|node| node.name == dir) {
            Some(at) => at,
            None => {
                self.dirs.push(TreeNode {
                    name: dir.to_owned(),
                    ..TreeNode::default()
                });
                self.dirs.len() - 1
            }
        };
        self.dirs[at].insert(&parts[1..], file);
    }

    fn sort(&mut self) {
        self.dirs.sort_by(|a, b| a.name.cmp(&b.name));
        self.files.sort_by(|a, b| a.path.cmp(&b.path));
        for dir in &mut self.dirs {
            dir.sort();
        }
    }

    /// Modified paths in display order (dirs first, then files), for
    /// keyboard selection movement in the tree.
    pub(crate) fn modified_order(&self, out: &mut Vec<String>) {
        for dir in &self.dirs {
            dir.modified_order(out);
        }
        for file in &self.files {
            if file.modified.is_some() {
                out.push(file.path.clone());
            }
        }
    }
}

/// Build the display tree from filtered files. Rendering flattens
/// single-child chains, `dsa -c` style.
pub(crate) fn build_tree(files: &[TreeFile]) -> TreeNode {
    let mut root = TreeNode::default();
    for file in files {
        let parts: Vec<&str> = file.path.split('/').collect();
        root.insert(&parts, file.clone());
    }
    root.sort();
    root
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RowKind {
    Context,
    Changed,
    Added,
    Removed,
    Hunk,
    Separator,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DiffRow {
    pub(crate) kind: RowKind,
    pub(crate) old_no: Option<usize>,
    pub(crate) old: String,
    pub(crate) new_no: Option<usize>,
    pub(crate) new: String,
    /// Char range inside `old`/`new` to emphasise (the part that changed).
    pub(crate) old_emph: Option<(usize, usize)>,
    pub(crate) new_emph: Option<(usize, usize)>,
}

impl DiffRow {
    fn plain(
        kind: RowKind,
        old_no: Option<usize>,
        old: String,
        new_no: Option<usize>,
        new: String,
    ) -> Self {
        Self {
            kind,
            old_no,
            old,
            new_no,
            new,
            old_emph: None,
            new_emph: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct DiffDocument {
    pub(crate) rows: Vec<DiffRow>,
    /// Syntax spans per old/new line (index = line number - 1),
    /// computed once over the whole file at load.
    pub(crate) old_hl: Vec<Vec<crate::highlight::HlSpan>>,
    pub(crate) new_hl: Vec<Vec<crate::highlight::HlSpan>>,
    pub(crate) binary: bool,
    /// A side exceeded the byte cap and was not loaded.
    pub(crate) too_large: bool,
    pub(crate) error: Option<String>,
}

/// Load HEAD vs working tree for one changed file and build its diff rows.
/// Untracked/added files diff against empty; deleted files diff to empty.
pub(crate) fn load_diff(root: &Path, file: &ChangedFile) -> DiffDocument {
    let old_bytes = if file.untracked() || file.index == 'A' {
        Vec::new()
    } else {
        let spec_path = file.old_path.as_deref().unwrap_or(&file.path);
        match git(root, &["cat-file", "-s", &format!("HEAD:{spec_path}")]) {
            Ok(size) => {
                let size: u64 = String::from_utf8_lossy(&size).trim().parse().unwrap_or(0);
                if size > MAX_DIFF_BYTES {
                    return DiffDocument {
                        too_large: true,
                        ..DiffDocument::default()
                    };
                }
                git(root, &["show", &format!("HEAD:{spec_path}")]).unwrap_or_default()
            }
            // No HEAD (fresh repo) or the path is not in HEAD: diff from empty.
            Err(_) => Vec::new(),
        }
    };
    let new_bytes = if file.deleted() {
        Vec::new()
    } else {
        let path = root.join(&file.path);
        match std::fs::metadata(&path) {
            Ok(meta) if meta.len() > MAX_DIFF_BYTES => {
                return DiffDocument {
                    too_large: true,
                    ..DiffDocument::default()
                };
            }
            Ok(_) => std::fs::read(&path).unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    };
    build_diff(&file.path, &old_bytes, &new_bytes)
}

pub(crate) fn build_diff(path: &str, old: &[u8], new: &[u8]) -> DiffDocument {
    let binary = [old, new]
        .iter()
        .any(|side| side.iter().take(8192).any(|&byte| byte == 0));
    if binary {
        return DiffDocument {
            binary: true,
            ..DiffDocument::default()
        };
    }
    let old_text = String::from_utf8_lossy(old);
    let new_text = String::from_utf8_lossy(new);
    let old_lines: Vec<String> = old_text.lines().map(expand_tabs).collect();
    let new_lines: Vec<String> = new_text.lines().map(expand_tabs).collect();
    DiffDocument {
        rows: side_by_side(&old_text, &new_text),
        old_hl: crate::highlight::highlight(path, &old_lines),
        new_hl: crate::highlight::highlight(path, &new_lines),
        ..DiffDocument::default()
    }
}

fn expand_tabs(line: &str) -> String {
    if !line.contains('\t') {
        return line.to_owned();
    }
    let mut out = String::with_capacity(line.len());
    for ch in line.chars() {
        if ch == '\t' {
            let pad = 4 - (out.chars().count() % 4);
            out.extend(std::iter::repeat_n(' ', pad));
        } else {
            out.push(ch);
        }
    }
    out
}

enum Op {
    Eq(usize, usize),
    Del(usize),
    Ins(usize),
}

fn diff_ops(old: &[String], new: &[String]) -> Vec<Op> {
    let mut start = 0;
    while start < old.len() && start < new.len() && old[start] == new[start] {
        start += 1;
    }
    let mut old_end = old.len();
    let mut new_end = new.len();
    while old_end > start && new_end > start && old[old_end - 1] == new[new_end - 1] {
        old_end -= 1;
        new_end -= 1;
    }
    let mut ops: Vec<Op> = (0..start).map(|i| Op::Eq(i, i)).collect();
    let (mid_old, mid_new) = (&old[start..old_end], &new[start..new_end]);
    if mid_old.is_empty()
        || mid_new.is_empty()
        || (mid_old.len() + 1) * (mid_new.len() + 1) > MAX_LCS_CELLS
    {
        // Pure insertion/deletion, or a middle too large to table: replace
        // the whole block. Pairing still lines the two sides up.
        ops.extend((0..mid_old.len()).map(|i| Op::Del(start + i)));
        ops.extend((0..mid_new.len()).map(|j| Op::Ins(start + j)));
    } else {
        // LCS lengths over the middle, then walk back from the far corner.
        let (n, m) = (mid_old.len(), mid_new.len());
        let mut table = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                table[i * (m + 1) + j] = if mid_old[i] == mid_new[j] {
                    table[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    table[(i + 1) * (m + 1) + j].max(table[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if mid_old[i] == mid_new[j] {
                ops.push(Op::Eq(start + i, start + j));
                i += 1;
                j += 1;
            } else if table[(i + 1) * (m + 1) + j] >= table[i * (m + 1) + j + 1] {
                ops.push(Op::Del(start + i));
                i += 1;
            } else {
                ops.push(Op::Ins(start + j));
                j += 1;
            }
        }
        ops.extend((i..n).map(|i| Op::Del(start + i)));
        ops.extend((j..m).map(|j| Op::Ins(start + j)));
    }
    ops.extend((0..old.len() - old_end).map(|k| Op::Eq(old_end + k, new_end + k)));
    ops
}

/// The changed char range of `a` against `b`: everything between the common
/// prefix and the common suffix.
fn emphasis(a: &str, b: &str) -> Option<(usize, usize)> {
    let a_chars: Vec<char> = a.chars().collect();
    let b_chars: Vec<char> = b.chars().collect();
    let mut prefix = 0;
    while prefix < a_chars.len() && prefix < b_chars.len() && a_chars[prefix] == b_chars[prefix] {
        prefix += 1;
    }
    let mut suffix = 0;
    while suffix < a_chars.len() - prefix
        && suffix < b_chars.len() - prefix
        && a_chars[a_chars.len() - 1 - suffix] == b_chars[b_chars.len() - 1 - suffix]
    {
        suffix += 1;
    }
    let end = a_chars.len() - suffix;
    (prefix < end).then_some((prefix, end))
}

/// Pair deletions with insertions into changed rows, fold unchanged runs to
/// [`CONTEXT`] lines around each change, and head each hunk delta-style.
pub(crate) fn side_by_side(old: &str, new: &str) -> Vec<DiffRow> {
    let old_lines: Vec<String> = old.lines().map(expand_tabs).collect();
    let new_lines: Vec<String> = new.lines().map(expand_tabs).collect();
    let ops = diff_ops(&old_lines, &new_lines);

    // Full row list before folding.
    let mut rows: Vec<DiffRow> = Vec::new();
    let mut pending_del: Vec<usize> = Vec::new();
    let mut pending_ins: Vec<usize> = Vec::new();
    let flush = |rows: &mut Vec<DiffRow>, del: &mut Vec<usize>, ins: &mut Vec<usize>| {
        let paired = del.len().min(ins.len());
        for k in 0..paired {
            let (o, n) = (del[k], ins[k]);
            rows.push(DiffRow {
                kind: RowKind::Changed,
                old_no: Some(o + 1),
                old: old_lines[o].clone(),
                new_no: Some(n + 1),
                new: new_lines[n].clone(),
                old_emph: emphasis(&old_lines[o], &new_lines[n]),
                new_emph: emphasis(&new_lines[n], &old_lines[o]),
            });
        }
        for &o in &del[paired..] {
            rows.push(DiffRow::plain(
                RowKind::Removed,
                Some(o + 1),
                old_lines[o].clone(),
                None,
                String::new(),
            ));
        }
        for &n in &ins[paired..] {
            rows.push(DiffRow::plain(
                RowKind::Added,
                None,
                String::new(),
                Some(n + 1),
                new_lines[n].clone(),
            ));
        }
        del.clear();
        ins.clear();
    };
    for op in ops {
        match op {
            Op::Eq(o, n) => {
                flush(&mut rows, &mut pending_del, &mut pending_ins);
                rows.push(DiffRow::plain(
                    RowKind::Context,
                    Some(o + 1),
                    old_lines[o].clone(),
                    Some(n + 1),
                    new_lines[n].clone(),
                ));
            }
            Op::Del(o) => pending_del.push(o),
            Op::Ins(n) => pending_ins.push(n),
        }
    }
    flush(&mut rows, &mut pending_del, &mut pending_ins);

    if rows.iter().all(|row| row.kind == RowKind::Context) {
        return Vec::new();
    }

    // Fold: keep CONTEXT rows around every changed row.
    let keep: Vec<bool> = (0..rows.len())
        .map(|i| {
            rows[i].kind != RowKind::Context
                || (i.saturating_sub(CONTEXT)..=(i + CONTEXT).min(rows.len() - 1))
                    .any(|j| rows[j].kind != RowKind::Context)
        })
        .collect();
    let mut out: Vec<DiffRow> = Vec::new();
    let mut i = 0;
    while i < rows.len() {
        if !keep[i] {
            let start = i;
            while i < rows.len() && !keep[i] {
                i += 1;
            }
            out.push(DiffRow::plain(
                RowKind::Separator,
                None,
                format!("⋯ {} unchanged lines ⋯", i - start),
                None,
                String::new(),
            ));
            continue;
        }
        // Hunk header for the kept run starting here.
        let hunk_start = i;
        while i < rows.len() && keep[i] {
            i += 1;
        }
        let hunk = &rows[hunk_start..i];
        let old_first = hunk.iter().find_map(|row| row.old_no).unwrap_or(0);
        let new_first = hunk.iter().find_map(|row| row.new_no).unwrap_or(0);
        let old_count = hunk.iter().filter(|row| row.old_no.is_some()).count();
        let new_count = hunk.iter().filter(|row| row.new_no.is_some()).count();
        out.push(DiffRow::plain(
            RowKind::Hunk,
            None,
            format!("@@ -{old_first},{old_count} +{new_first},{new_count} @@"),
            None,
            String::new(),
        ));
        out.extend(hunk.iter().cloned());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn porcelain_parses_statuses_renames_and_spaces() {
        let out = b" M src/app.rs\0?? new file.txt\0R  renamed.rs\0old name.rs\0A  added.rs\0 D gone.rs\0";
        let files = parse_porcelain_z(out);
        assert_eq!(files.len(), 5);
        assert_eq!(files[0].path, "src/app.rs");
        assert_eq!(files[0].status_label(), "modified");
        assert_eq!(files[1].status_label(), "untracked");
        assert_eq!(files[1].file_name(), "new file.txt");
        assert_eq!(files[2].old_path.as_deref(), Some("old name.rs"));
        assert_eq!(files[2].status_label(), "renamed");
        assert_eq!(files[3].status_label(), "added");
        assert!(files[4].deleted());
    }

    #[test]
    fn numstat_parses_counts_binary_and_renames() {
        let out = b"3\t1\tsrc/app.rs\0-\t-\timg.png\x002\t0\t\0old.rs\0new.rs\0";
        let counts = parse_numstat_z(out);
        assert_eq!(counts["src/app.rs"], (Some(3), Some(1)));
        assert_eq!(counts["img.png"], (None, None));
        assert_eq!(counts["new.rs"], (Some(2), Some(0)));
    }

    #[test]
    fn identical_text_has_no_rows() {
        assert!(side_by_side("a\nb\n", "a\nb\n").is_empty());
        assert!(side_by_side("", "").is_empty());
    }

    #[test]
    fn changed_lines_pair_up_with_emphasis() {
        let rows = side_by_side("one\nlet x = 1;\nthree\n", "one\nlet x = 2;\nthree\nfour\n");
        let changed: Vec<&DiffRow> = rows
            .iter()
            .filter(|row| row.kind == RowKind::Changed)
            .collect();
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].old, "let x = 1;");
        assert_eq!(changed[0].new, "let x = 2;");
        assert_eq!(changed[0].old_no, Some(2));
        assert_eq!(changed[0].old_emph, Some((8, 9)));
        assert_eq!(changed[0].new_emph, Some((8, 9)));
        let added: Vec<&DiffRow> = rows
            .iter()
            .filter(|row| row.kind == RowKind::Added)
            .collect();
        assert_eq!(added.len(), 1);
        assert_eq!(added[0].new, "four");
        assert_eq!(rows[0].kind, RowKind::Hunk);
    }

    #[test]
    fn long_unchanged_runs_fold_to_context() {
        let old: String = (1..=40).map(|n| format!("line {n}\n")).collect();
        let new = old.replace("line 20\n", "line twenty\n");
        let rows = side_by_side(&old, &new);
        let separators: Vec<&DiffRow> = rows
            .iter()
            .filter(|row| row.kind == RowKind::Separator)
            .collect();
        assert_eq!(separators.len(), 2);
        // 3 context + changed + 3 context, plus hunk and separators.
        assert_eq!(rows.len(), 7 + 1 + 2);
        let context: Vec<&DiffRow> = rows
            .iter()
            .filter(|row| row.kind == RowKind::Context)
            .collect();
        assert_eq!(context.first().unwrap().old_no, Some(17));
        assert_eq!(context.last().unwrap().old_no, Some(23));
    }

    #[test]
    fn pure_deletion_and_binary_detection() {
        let rows = side_by_side("a\nb\nc\n", "a\nc\n");
        let removed: Vec<&DiffRow> = rows
            .iter()
            .filter(|row| row.kind == RowKind::Removed)
            .collect();
        assert_eq!(removed.len(), 1);
        assert_eq!(removed[0].old, "b");
        assert!(build_diff("a.txt", b"a\0b", b"a\0c").binary);
        assert!(!build_diff("a.txt", b"a\n", b"b\n").binary);
    }

    #[test]
    fn tabs_expand_for_alignment() {
        let rows = side_by_side("\tx\n", "\ty\n");
        let changed = rows
            .iter()
            .find(|row| row.kind == RowKind::Changed)
            .unwrap();
        assert_eq!(changed.old, "    x");
        assert_eq!(changed.new, "    y");
    }
}
