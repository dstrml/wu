use crate::git_cli::{Git, git_binary};
use anyhow::{Context as _, Result, ensure};
use collections::HashSet;
use futures::{FutureExt as _, future::Shared};
use gpui::{App, Global, Task};
use language::{Buffer, BufferEvent};
use serde::{Deserialize, Serialize};
use std::{
    ffi::OsString,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime},
};
use util::ResultExt as _;

const MAX_UNTRACKED_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_UNTRACKED_FILES: usize = 20_000;
const MAX_UNTRACKED_BYTES: u64 = 256 * 1024 * 1024;
const SNAPSHOT_TIMEOUT: Duration = Duration::from_secs(10);
const SYMLINK_MODE: &str = "120000";
const SUBMODULE_MODE: &str = "160000";
const EXECUTABLE_MODE: &str = "100755";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Blob {
    pub oid: String,
    pub mode: String,
}

impl Blob {
    fn is_regular(&self) -> bool {
        self.mode != SYMLINK_MODE
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FileChange {
    pub path: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub before: Option<Blob>,
    pub after: Option<Blob>,
    /// The user or another chat also changed this file during the turn, so undoing it could lose their work.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    /// No edit tool of the agent named this file, so the change could be the user's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsure: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub undone: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub kept: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TurnChanges {
    pub id: String,
    pub root: PathBuf,
    pub files: Vec<FileChange>,
}

impl TurnChanges {
    pub fn line_counts(&self) -> (u32, u32) {
        self.files.iter().fold((0, 0), |(added, removed), file| {
            (
                added + file.added.unwrap_or_default(),
                removed + file.removed.unwrap_or_default(),
            )
        })
    }

    pub fn is_undone(&self) -> bool {
        self.files.iter().any(|file| file.undone)
    }

    pub fn can_undo(&self) -> bool {
        self.files.iter().any(|file| !file.locked && !file.undone)
    }
}

pub struct FileContents {
    pub path: String,
    pub before: Option<String>,
    pub after: Option<String>,
    pub is_binary: bool,
}

#[derive(Debug)]
pub(crate) struct Snapshot {
    pub root: PathBuf,
    tree: String,
    head: Option<String>,
    left_out: HashSet<String>,
    taken_at: SystemTime,
}

impl Snapshot {
    fn leaves_out(&self, path: &str) -> bool {
        // A repository inside the project is listed as one folder.
        self.left_out.contains(path)
            || path
                .match_indices('/')
                .any(|(index, _)| self.left_out.contains(&path[..=index]))
    }

    pub fn same_commit(&self, other: &Snapshot) -> bool {
        self.head == other.head
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

enum OnDisk {
    Missing,
    /// `stored_oid` is for files Git keeps with CRLF, which a hash outside the index would convert.
    File {
        oid: String,
        stored_oid: Option<String>,
    },
    Link {
        oid: String,
    },
    Other,
}

impl OnDisk {
    fn matches(&self, blob: Option<&Blob>) -> bool {
        match (self, blob) {
            (OnDisk::Missing, None) => true,
            (OnDisk::File { oid, stored_oid }, Some(blob)) => {
                blob.is_regular() && (*oid == blob.oid || stored_oid.as_ref() == Some(&blob.oid))
            }
            (OnDisk::Link { oid }, Some(blob)) => !blob.is_regular() && *oid == blob.oid,
            _ => false,
        }
    }
}

/// Keeps what the files looked like in a store of its own, so the project's repository is never written to.
#[derive(Clone)]
pub(crate) struct Snapshots {
    git_binary: PathBuf,
    cwd: PathBuf,
    store: PathBuf,
    too_slow: Arc<AtomicBool>,
}

pub(crate) type SnapshotTask = Shared<Task<Option<Arc<Snapshot>>>>;

impl Snapshots {
    pub fn new(git_binary: PathBuf, cwd: PathBuf, store: PathBuf) -> Self {
        Self {
            git_binary,
            cwd,
            store,
            too_slow: Arc::default(),
        }
    }

    pub fn for_chat(directory: &Path, chat_id: &str, cwd: PathBuf, cx: &App) -> Self {
        Self::new(git_binary(cx), cwd, snapshot_store(directory, chat_id))
    }

    pub fn take_in_background(&self, cx: &App) -> SnapshotTask {
        if self.too_slow.load(Ordering::Relaxed) {
            return Task::ready(None).shared();
        }
        let snapshots = self.clone();
        let timeout = cx.background_executor().timer(SNAPSHOT_TIMEOUT);
        cx.background_executor()
            .spawn(async move {
                let taken = std::pin::pin!(snapshots.take());
                match futures::future::select(taken, timeout).await {
                    futures::future::Either::Left((taken, _)) => {
                        taken.log_err().flatten().map(Arc::new)
                    }
                    futures::future::Either::Right(_) => {
                        log::warn!(
                            "{} is too large to list what agents change in it",
                            snapshots.cwd.display()
                        );
                        snapshots.too_slow.store(true, Ordering::Relaxed);
                        None
                    }
                }
            })
            .shared()
    }

    pub async fn take(&self) -> Result<Option<Snapshot>> {
        let taken_at = SystemTime::now();
        let in_cwd = Git::new(self.git_binary.clone(), self.cwd.clone());
        let Ok(root) = in_cwd.run(&["rev-parse", "--show-toplevel"]).await else {
            return Ok(None);
        };
        if root.is_empty() {
            return Ok(None);
        }
        let root = PathBuf::from(root);
        let project_index = self.repository_path(&root, "index").await?;
        let git = self.git(&root).await?;
        let index = self.store.join(format!("index-{}", uuid::Uuid::new_v4()));
        let _remove_index = util::defer({
            let index = index.clone();
            move || {
                std::fs::remove_file(index).ok();
            }
        });
        if project_index.exists() {
            copy_index(&project_index, &index).context("failed to copy the Git index")?;
        }
        let git = git.env("GIT_INDEX_FILE", &index);
        let mut left_out = HashSet::default();
        let added = git.run(&["add", "--update", "--ignore-errors"]).await;
        if let Err(error) = added {
            log::warn!("some files can't be read, so their changes aren't listed: {error:#}");
            let unread = git
                .run(&["diff-files", "--name-only", "--ignore-submodules=all", "-z"])
                .await?;
            left_out.extend(
                unread
                    .split('\0')
                    .filter(|path| !path.is_empty())
                    .map(str::to_string),
            );
        }
        let untracked = git
            .bytes(&["ls-files", "--others", "--exclude-standard", "-z"], None)
            .await?;
        let mut listed = Vec::new();
        let (mut listed_files, mut listed_bytes) = (0, 0);
        for path in untracked.split(|byte| *byte == 0) {
            let Some(path) = std::str::from_utf8(path)
                .ok()
                .filter(|path| !path.is_empty())
            else {
                continue;
            };
            let Some(size) = size_to_keep(&root.join(path)) else {
                left_out.insert(path.to_string());
                continue;
            };
            listed.extend_from_slice(path.as_bytes());
            listed.push(0);
            listed_files += 1;
            listed_bytes += size;
            if listed_files > MAX_UNTRACKED_FILES || listed_bytes > MAX_UNTRACKED_BYTES {
                log::warn!(
                    "{} has too many files outside Git to list what agents change in it",
                    root.display()
                );
                self.too_slow.store(true, Ordering::Relaxed);
                return Ok(None);
            }
        }
        if !listed.is_empty() {
            git.bytes(
                &["update-index", "--add", "--remove", "-z", "--stdin"],
                Some(&listed),
            )
            .await?;
        }
        let tree = git.run(&["write-tree"]).await?;
        let head = git
            .run(&["rev-parse", "--quiet", "--verify", "HEAD"])
            .await
            .ok();
        Ok(Some(Snapshot {
            root,
            tree,
            head,
            left_out,
            taken_at,
        }))
    }

    async fn repository_path(&self, root: &Path, name: &str) -> Result<PathBuf> {
        let path = Git::new(self.git_binary.clone(), root)
            .run(&["rev-parse", "--git-path", name])
            .await?;
        Ok(root.join(path))
    }

    async fn git(&self, root: &Path) -> Result<Git> {
        let objects = self.store.join("objects");
        std::fs::create_dir_all(&objects).context("failed to create the snapshot folder")?;
        let project_objects = self.repository_path(root, "objects").await?;
        Ok(Git::new(self.git_binary.clone(), root)
            .env("GIT_OBJECT_DIRECTORY", objects)
            .env(
                "GIT_ALTERNATE_OBJECT_DIRECTORIES",
                quoted_alternate(&project_objects),
            )
            .configure("core.safecrlf=false")
            .configure("core.splitIndex=false")
            .configure("core.hooksPath=/dev/null"))
    }

    pub async fn compare(&self, before: &Snapshot, after: &Snapshot) -> Result<Vec<FileChange>> {
        if before.root != after.root || before.tree == after.tree {
            return Ok(Vec::new());
        }
        let output = self
            .git(&after.root)
            .await?
            .bytes(
                &[
                    "diff-tree",
                    "-r",
                    "-z",
                    "--raw",
                    "--numstat",
                    "--no-renames",
                    "--no-ext-diff",
                    "--no-textconv",
                    &before.tree,
                    &after.tree,
                ],
                None,
            )
            .await?;
        let mut files = parse_changes(&output);
        let ignore_rules_changed = files
            .iter()
            .any(|file| file.path == ".gitignore" || file.path.ends_with("/.gitignore"));
        let deleted: HashSet<String> = files
            .iter()
            .filter(|file| file.after.is_none())
            .filter_map(|file| Some(file.before.as_ref()?.oid.clone()))
            .collect();
        let renamed_by_case: HashSet<PathBuf> = files
            .iter()
            .filter(|file| file.after.is_none())
            .filter_map(|file| std::fs::canonicalize(after.root.join(&file.path)).ok())
            .collect();
        for file in files.iter_mut().filter(|file| file.before.is_none()) {
            file.locked = renamed_by_case.contains(&resolved(&after.root.join(&file.path)));
        }
        files.retain(|file| {
            if before.leaves_out(&file.path) || after.leaves_out(&file.path) {
                return false;
            }
            let on_disk = std::fs::symlink_metadata(after.root.join(&file.path));
            let replaced_by_folder = on_disk.as_ref().is_ok_and(std::fs::Metadata::is_dir);
            match (&file.before, &file.after) {
                // Newly ignored, not deleted.
                (Some(_), None) => on_disk.is_err() || replaced_by_folder,
                // An older file that only stopped being ignored would look like one the agent made.
                (None, Some(created)) if ignore_rules_changed => {
                    deleted.contains(&created.oid)
                        || on_disk
                            .and_then(|metadata| {
                                metadata.created().or_else(|_| metadata.modified())
                            })
                            .is_ok_and(|created_at| created_at >= before.taken_at)
                }
                _ => true,
            }
        });
        Ok(files)
    }

    pub async fn all_contents(&self, changes: &TurnChanges) -> Result<Vec<FileContents>> {
        let git = self.git(&changes.root).await?;
        let mut files = Vec::with_capacity(changes.files.len());
        for file in &changes.files {
            let mut is_binary = false;
            let mut sides = [None, None];
            for (side, blob) in sides.iter_mut().zip([&file.before, &file.after]) {
                if let Some(blob) = blob {
                    let text = text_or_none(read_blob(&git, &file.path, blob).await?);
                    is_binary |= text.is_none();
                    *side = Some(text.unwrap_or_default());
                }
            }
            let [before, after] = sides;
            files.push(FileContents {
                path: file.path.clone(),
                before,
                after,
                is_binary,
            });
        }
        Ok(files)
    }

    pub async fn apply(
        &self,
        changes: &mut TurnChanges,
        direction: Direction,
        unsaved: &HashSet<PathBuf>,
    ) -> Result<usize> {
        let git = self.git(&changes.root).await?;
        let mut kept = 0;
        let mut files: Vec<&mut FileChange> = changes.files.iter_mut().collect();
        // A file can only come back once the folder that took its name is gone.
        files.sort_by_key(|file| match direction {
            Direction::Undo => file.before.is_some(),
            Direction::Redo => file.after.is_some(),
        });
        for file in files {
            file.kept = false;
            if file.locked || file.undone == (direction == Direction::Undo) {
                continue;
            }
            let applied = if unsaved.contains(&changes.root.join(&file.path)) {
                false
            } else {
                match self.apply_to_file(&git, file, direction).await {
                    Ok(applied) => applied,
                    Err(error) => {
                        log::warn!("couldn't change {} back: {error:#}", file.path);
                        false
                    }
                }
            };
            if applied {
                file.undone = direction == Direction::Undo;
            } else {
                file.kept = true;
                kept += 1;
            }
        }
        Ok(kept)
    }

    async fn apply_to_file(
        &self,
        git: &Git,
        file: &FileChange,
        direction: Direction,
    ) -> Result<bool> {
        let (from, to) = match direction {
            Direction::Undo => (file.after.as_ref(), file.before.as_ref()),
            Direction::Redo => (file.before.as_ref(), file.after.as_ref()),
        };
        let path = git.directory().join(&file.path);
        let on_disk = read_on_disk(git, &file.path, &path).await?;
        if on_disk.matches(from) {
            let Some(to) = to else {
                std::fs::remove_file(&path)?;
                remove_empty_parents(&path, git.directory(), &resolved(&self.cwd));
                return Ok(true);
            };
            let keeps_lf = match from {
                Some(from) => keeps_lf(git, &file.path, &path, from).await?,
                None => false,
            };
            let contents = read_version(git, &file.path, to, keeps_lf).await?;
            let replaces_other_kind =
                from.is_some_and(|from| from.is_regular() != to.is_regular()) || !to.is_regular();
            if replaces_other_kind && from.is_some() {
                std::fs::remove_file(&path)?;
            }
            write_file(&path, &contents, to)?;
            return Ok(true);
        }
        if on_disk.matches(to) {
            return Ok(true);
        }
        let (Some(from), Some(to), OnDisk::File { .. }) = (from, to, &on_disk) else {
            return Ok(false);
        };
        if !from.is_regular() || !to.is_regular() {
            return Ok(false);
        }
        let Some(merged) = self.merge(git, file, &path, from, to).await? else {
            return Ok(false);
        };
        write_file(&path, &merged, to)?;
        Ok(true)
    }

    async fn merge(
        &self,
        git: &Git,
        file: &FileChange,
        path: &Path,
        from: &Blob,
        to: &Blob,
    ) -> Result<Option<Vec<u8>>> {
        let scratch = self.store.join(format!("merge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&scratch)?;
        let _remove_scratch = util::defer({
            let scratch = scratch.clone();
            move || {
                std::fs::remove_dir_all(scratch).ok();
            }
        });
        let current = scratch.join("current");
        let base = scratch.join("base");
        let other = scratch.join("other");
        std::fs::copy(path, &current)?;
        let keeps_lf = keeps_lf(git, &file.path, path, from).await?;
        std::fs::write(&base, read_version(git, &file.path, from, keeps_lf).await?)?;
        std::fs::write(&other, read_version(git, &file.path, to, keeps_lf).await?)?;
        let output = git
            .output(
                &[
                    "merge-file".as_ref(),
                    "-p".as_ref(),
                    "-q".as_ref(),
                    current.as_os_str(),
                    base.as_os_str(),
                    other.as_os_str(),
                ],
                None,
            )
            .await?;
        Ok(output.status.success().then_some(output.stdout))
    }
}

/// `None` for what a snapshot leaves out: big or unreadable files and folders with their own repository.
fn size_to_keep(path: &Path) -> Option<u64> {
    let metadata = std::fs::symlink_metadata(path).ok()?;
    if metadata.is_symlink() {
        return Some(0);
    }
    (metadata.is_file()
        && metadata.len() < MAX_UNTRACKED_FILE_BYTES
        && std::fs::File::open(path).is_ok())
    .then_some(metadata.len())
}

/// Git rereads files as new as its index, so the copy must not look newer than it is.
fn copy_index(from: &Path, to: &Path) -> Result<()> {
    let modified = std::fs::metadata(from)?.modified()?;
    std::fs::copy(from, to)?;
    let copy = std::fs::File::options().write(true).open(to)?;
    Ok(copy.set_modified(modified)?)
}

async fn read_blob(git: &Git, path: &str, blob: &Blob) -> Result<Vec<u8>> {
    if !blob.is_regular() {
        return git.bytes(&["cat-file", "blob", &blob.oid], None).await;
    }
    git.bytes(
        &[
            "cat-file",
            "--filters",
            &format!("--path={path}"),
            &blob.oid,
        ],
        None,
    )
    .await
}

async fn read_version(git: &Git, path: &str, blob: &Blob, keeps_lf: bool) -> Result<Vec<u8>> {
    if keeps_lf {
        git.bytes(&["cat-file", "blob", &blob.oid], None).await
    } else {
        read_blob(git, path, blob).await
    }
}

/// With `core.autocrlf` a checkout gets CRLF, but the file on disk can still have plain LF.
async fn keeps_lf(git: &Git, relative: &str, path: &Path, blob: &Blob) -> Result<bool> {
    if !blob.is_regular() || contains_crlf(&std::fs::read(path)?) {
        return Ok(false);
    }
    let checked_out = read_blob(git, relative, blob).await?;
    if !contains_crlf(&checked_out) {
        return Ok(false);
    }
    let stored = read_version(git, relative, blob, true).await?;
    let without_cr = String::from_utf8_lossy(&checked_out).replace("\r\n", "\n");
    Ok(without_cr.as_bytes() == stored)
}

fn contains_crlf(contents: &[u8]) -> bool {
    contents.windows(2).any(|pair| pair == b"\r\n")
}

async fn read_on_disk(git: &Git, relative: &str, path: &Path) -> Result<OnDisk> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::NotADirectory
            ) =>
        {
            return Ok(OnDisk::Missing);
        }
        Err(error) => return Err(error.into()),
    };
    let oid = |output: Vec<u8>| anyhow::Ok(String::from_utf8(output)?.trim().to_string());
    if metadata.is_symlink() {
        let target = std::fs::read_link(path)?;
        let target = target
            .to_str()
            .context("the link target isn't valid text")?;
        let output = git
            .bytes(&["hash-object", "--stdin"], Some(target.as_bytes()))
            .await?;
        return Ok(OnDisk::Link { oid: oid(output)? });
    }
    if !metadata.is_file() {
        return Ok(OnDisk::Other);
    }
    let contents = std::fs::read(path)?;
    let output = git
        .bytes(
            &["hash-object", "--stdin", &format!("--path={relative}")],
            Some(&contents),
        )
        .await?;
    let stored_oid = if contains_crlf(&contents) {
        let output = git
            .bytes(&["hash-object", "--stdin", "--no-filters"], Some(&contents))
            .await?;
        Some(oid(output)?)
    } else {
        None
    };
    Ok(OnDisk::File {
        oid: oid(output)?,
        stored_oid,
    })
}

fn write_file(path: &Path, contents: &[u8], blob: &Blob) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if !blob.is_regular() {
        return write_link(path, std::str::from_utf8(contents)?);
    }
    std::fs::write(path, contents)?;
    set_executable(path, blob.mode == EXECUTABLE_MODE)
}

#[cfg(unix)]
fn write_link(path: &Path, target: &str) -> Result<()> {
    Ok(std::os::unix::fs::symlink(target, path)?)
}

#[cfg(not(unix))]
fn write_link(path: &Path, target: &str) -> Result<()> {
    Ok(std::fs::write(path, target)?)
}

#[cfg(unix)]
fn set_executable(path: &Path, executable: bool) -> Result<()> {
    use std::os::unix::fs::PermissionsExt as _;
    let mut permissions = std::fs::metadata(path)?.permissions();
    let mode = permissions.mode();
    let wanted = if executable {
        mode | (mode & 0o444) >> 2
    } else {
        mode & !0o111
    };
    if wanted != mode {
        permissions.set_mode(wanted);
        std::fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn set_executable(_: &Path, _: bool) -> Result<()> {
    Ok(())
}

fn remove_empty_parents(path: &Path, root: &Path, project: &Path) {
    let mut parent = path.parent();
    while let Some(directory) = parent
        && directory != root
        && directory != project
        && directory.starts_with(root)
        && std::fs::remove_dir(directory).is_ok()
    {
        parent = directory.parent();
    }
}

/// Git splits this variable on `:` or `;` unless the path is quoted.
fn quoted_alternate(path: &Path) -> OsString {
    match path.to_str() {
        Some(path) => {
            let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
            format!("\"{escaped}\"").into()
        }
        None => path.as_os_str().to_owned(),
    }
}

fn parse_changes(output: &[u8]) -> Vec<FileChange> {
    let mut fields = output
        .split(|byte| *byte == 0)
        .map(|field| std::str::from_utf8(field).ok());
    let mut files: Vec<FileChange> = Vec::new();
    while let Some(field) = fields.next() {
        let Some(field) = field else {
            continue;
        };
        if let Some(raw) = field.strip_prefix(':') {
            let path = fields.next().flatten();
            if let Some(file) = path.and_then(|path| parse_raw_change(raw, path)) {
                files.push(file);
            }
        } else if let Some((added, rest)) = field.split_once('\t')
            && let Some((removed, path)) = rest.split_once('\t')
            && let Some(file) = files.iter_mut().find(|file| file.path == path)
        {
            file.added = added.parse().ok();
            file.removed = removed.parse().ok();
        }
    }
    files
}

fn parse_raw_change(raw: &str, path: &str) -> Option<FileChange> {
    let mut parts = raw.split(' ');
    let [before_mode, after_mode, before_oid, after_oid] =
        [parts.next()?, parts.next()?, parts.next()?, parts.next()?];
    if before_mode == SUBMODULE_MODE || after_mode == SUBMODULE_MODE {
        return None;
    }
    let blob = |mode: &str, oid: &str| {
        (mode != "000000").then(|| Blob {
            oid: oid.to_string(),
            mode: mode.to_string(),
        })
    };
    Some(FileChange {
        path: path.to_string(),
        added: None,
        removed: None,
        before: blob(before_mode, before_oid),
        after: blob(after_mode, after_oid),
        locked: false,
        unsure: false,
        undone: false,
        kept: false,
    })
}

struct Write {
    chat: Option<String>,
    path: PathBuf,
    at: Instant,
}

struct ActiveTurn {
    id: u64,
    chat: String,
    cwd: PathBuf,
    changes_files: bool,
    started: Instant,
    ended: Option<Instant>,
}

#[derive(Default)]
struct WriteLog {
    writes: Vec<Write>,
    turns: Vec<ActiveTurn>,
    next_turn: u64,
}

impl Global for WriteLog {}

pub(crate) fn watch_user_saves(cx: &mut App) {
    cx.observe_new(|_: &mut Buffer, _, cx| {
        cx.subscribe_self(|buffer, event: &BufferEvent, cx| {
            if is_any_turn_watched(cx)
                && matches!(event, BufferEvent::Saved)
                && let Some(file) = buffer.file().and_then(|file| file.as_local())
            {
                let path = file.abs_path(cx);
                log_write(None, path, cx);
            }
        })
        .detach();
    })
    .detach();
}

fn is_any_turn_watched(cx: &App) -> bool {
    cx.try_global::<WriteLog>()
        .is_some_and(|log| !log.turns.is_empty())
}

pub(crate) fn log_reverted(paths: impl IntoIterator<Item = PathBuf>, cx: &mut App) {
    if is_any_turn_watched(cx) {
        for path in paths {
            log_write(None, path, cx);
        }
    }
}

pub(crate) fn log_write(chat: Option<&str>, path: PathBuf, cx: &mut App) {
    cx.default_global::<WriteLog>().writes.push(Write {
        chat: chat.map(str::to_string),
        path,
        at: Instant::now(),
    });
}

pub(crate) fn log_turn_started(chat: &str, cwd: PathBuf, cx: &mut App) -> u64 {
    let log = cx.default_global::<WriteLog>();
    log.next_turn += 1;
    let id = log.next_turn;
    log.turns.push(ActiveTurn {
        id,
        chat: chat.to_string(),
        cwd,
        changes_files: false,
        started: Instant::now(),
        ended: None,
    });
    id
}

pub(crate) fn log_turn_changes_files(id: u64, cx: &mut App) {
    for turn in &mut cx.default_global::<WriteLog>().turns {
        if turn.id == id {
            turn.changes_files = true;
        }
    }
}

pub(crate) fn log_chat_closed(chat: &str, cx: &mut App) {
    let open: Vec<u64> = cx
        .default_global::<WriteLog>()
        .turns
        .iter()
        .filter(|turn| turn.chat == chat && turn.ended.is_none())
        .map(|turn| turn.id)
        .collect();
    for id in open {
        log_turn_ended(id, Instant::now(), cx);
    }
}

pub(crate) fn log_turn_ended(id: u64, agent_stopped: Instant, cx: &mut App) -> TurnWriters {
    cx.default_global::<WriteLog>().end_turn(id, agent_stopped)
}

impl WriteLog {
    /// The chat's next turn can already be writing when the last snapshot of this one is done.
    fn end_turn(&mut self, id: u64, agent_stopped: Instant) -> TurnWriters {
        let mut writers = TurnWriters::default();
        if let Some(turn) = self
            .turns
            .iter_mut()
            .find(|turn| turn.id == id && turn.ended.is_none())
        {
            turn.ended = Some(Instant::now());
            let started = turn.started;
            let chat = turn.chat.clone();
            for write in self.writes.iter().filter(|write| write.at >= started) {
                if write.chat.as_ref() == Some(&chat) && write.at <= agent_stopped {
                    writers.own.push(write.path.clone());
                } else {
                    writers.others.push(write.path.clone());
                }
            }
            writers.other_chats = self
                .turns
                .iter()
                .filter(|other| {
                    other.chat != chat
                        && other.changes_files
                        && other.ended.is_none_or(|ended| ended >= started)
                })
                .map(|other| other.cwd.clone())
                .collect();
        }
        let oldest = self
            .turns
            .iter()
            .filter(|turn| turn.ended.is_none())
            .map(|turn| turn.started)
            .min();
        self.turns.retain(|turn| match (turn.ended, oldest) {
            (Some(ended), Some(oldest)) => ended >= oldest,
            (Some(_), None) => false,
            (None, _) => true,
        });
        self.writes
            .retain(|write| oldest.is_some_and(|oldest| write.at >= oldest));
        writers
    }
}

#[derive(Default)]
pub(crate) struct TurnWriters {
    own: Vec<PathBuf>,
    others: Vec<PathBuf>,
    other_chats: Vec<PathBuf>,
}

pub(crate) fn attribute_changes(
    files: &mut Vec<FileChange>,
    root: &Path,
    same_commit: bool,
    writers: TurnWriters,
) {
    let resolve = |paths: Vec<PathBuf>| -> HashSet<PathBuf> {
        paths.iter().map(|path| resolved(path)).collect()
    };
    let root = resolved(root);
    let own = resolve(writers.own);
    let others = resolve(writers.others);
    let other_chat_worked_here = resolve(writers.other_chats)
        .iter()
        .any(|cwd| cwd.starts_with(&root));
    files.retain_mut(|file| {
        let path = resolved(&root.join(&file.path));
        let by_agent = own.contains(&path);
        let by_other = others.contains(&path);
        file.unsure = !by_agent;
        // A checkout or pull changes files nobody named, and it may have been the user's.
        file.locked |= by_other || (!by_agent && (other_chat_worked_here || !same_commit));
        by_agent || !by_other
    });
}

fn resolved(path: &Path) -> PathBuf {
    if let Ok(path) = std::fs::canonicalize(path) {
        return path;
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return path.to_path_buf();
    };
    if parent.as_os_str().is_empty() {
        return path.to_path_buf();
    }
    resolved(parent).join(name)
}

fn text_or_none(contents: Vec<u8>) -> Option<String> {
    String::from_utf8(contents)
        .ok()
        .filter(|text| !text.contains('\0'))
}

pub(crate) fn snapshot_store(directory: &Path, chat_id: &str) -> PathBuf {
    directory.join(format!("{chat_id}.snapshots"))
}

pub(crate) fn remove_store(store: &Path) -> Result<()> {
    ensure!(
        store
            .extension()
            .is_some_and(|extension| extension == "snapshots"),
        "{} isn't a snapshot folder",
        store.display()
    );
    match std::fs::remove_dir_all(store) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error.into()),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Repository {
        _directory: tempfile::TempDir,
        root: PathBuf,
        snapshots: Snapshots,
    }

    impl Repository {
        fn new() -> Self {
            let directory = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(directory.path()).unwrap();
            let root = base.join("project: one");
            std::fs::create_dir_all(&root).unwrap();
            let repository = Self {
                snapshots: Snapshots::new("git".into(), root.clone(), base.join("x.snapshots")),
                root,
                _directory: directory,
            };
            repository.git(&["init", "-q"]);
            repository
        }

        fn git(&self, args: &[&str]) -> String {
            let git = Git::new("git".into(), self.root.clone())
                .env("GIT_AUTHOR_NAME", "a")
                .env("GIT_AUTHOR_EMAIL", "a@b")
                .env("GIT_COMMITTER_NAME", "a")
                .env("GIT_COMMITTER_EMAIL", "a@b");
            smol::block_on(git.run(args)).unwrap()
        }

        fn write(&self, path: &str, contents: &str) {
            let path = self.root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, contents).unwrap();
        }

        fn read(&self, path: &str) -> Option<String> {
            std::fs::read_to_string(self.root.join(path)).ok()
        }

        fn take(&self) -> Snapshot {
            smol::block_on(self.snapshots.take()).unwrap().unwrap()
        }

        fn turn(&self, change: impl FnOnce(&Self)) -> TurnChanges {
            let before = self.take();
            change(self);
            let after = self.take();
            TurnChanges {
                id: "turn".into(),
                root: self.root.clone(),
                files: smol::block_on(self.snapshots.compare(&before, &after)).unwrap(),
            }
        }

        fn apply(&self, changes: &mut TurnChanges, direction: Direction) -> usize {
            smol::block_on(
                self.snapshots
                    .apply(changes, direction, &HashSet::default()),
            )
            .unwrap()
        }
    }

    fn paths(changes: &TurnChanges) -> Vec<&str> {
        changes
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect()
    }

    #[test]
    fn undo_and_redo_cover_edits_new_files_and_deletions() {
        let repository = Repository::new();
        repository.write("edited.txt", "one\ntwo\n");
        repository.write("deleted.txt", "gone\n");
        repository.write("user.txt", "committed\n");
        repository.git(&["add", "-A"]);
        repository.git(&["commit", "-qm", "start"]);
        repository.write("user.txt", "the user's own change\n");
        let status = repository.git(&["status", "--porcelain"]);

        let mut changes = repository.turn(|repository| {
            repository.write("edited.txt", "one\n2\nthree\n");
            repository.write("new/deep/file ünï.txt", "hello\n");
            std::fs::remove_file(repository.root.join("deleted.txt")).unwrap();
        });
        assert_eq!(
            paths(&changes),
            ["deleted.txt", "edited.txt", "new/deep/file ünï.txt"]
        );
        assert_eq!(changes.line_counts(), (3, 2));

        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert!(changes.is_undone());
        assert_eq!(repository.read("edited.txt").unwrap(), "one\ntwo\n");
        assert_eq!(repository.read("deleted.txt").unwrap(), "gone\n");
        assert!(!repository.root.join("new").exists());
        assert_eq!(
            repository.read("user.txt").unwrap(),
            "the user's own change\n"
        );
        assert_eq!(repository.git(&["status", "--porcelain"]), status);
        assert!(
            repository
                .git(&["count-objects", "-v"])
                .contains("garbage: 0")
        );

        assert_eq!(repository.apply(&mut changes, Direction::Redo), 0);
        assert!(!changes.is_undone());
        assert_eq!(repository.read("edited.txt").unwrap(), "one\n2\nthree\n");
        assert_eq!(repository.read("new/deep/file ünï.txt").unwrap(), "hello\n");
        assert_eq!(repository.read("deleted.txt"), None);
    }

    #[test]
    fn undo_keeps_edits_made_since_and_leaves_overlapping_ones_alone() {
        let repository = Repository::new();
        let lines = |first: &str, last: &str| format!("{first}\nb\nc\nd\ne\nf\ng\n{last}\n");
        repository.write("apart.txt", &lines("a", "h"));
        repository.write("overlap.txt", "a\n");
        let mut changes = repository.turn(|repository| {
            repository.write("apart.txt", &lines("agent", "h"));
            repository.write("overlap.txt", "agent\n");
            repository.write("created.txt", "agent\n");
        });
        repository.write("apart.txt", &lines("agent", "user"));
        repository.write("overlap.txt", "agent and user\n");
        repository.write("created.txt", "agent and user\n");

        assert_eq!(repository.apply(&mut changes, Direction::Undo), 2);
        assert_eq!(repository.read("apart.txt").unwrap(), lines("a", "user"));
        assert_eq!(repository.read("overlap.txt").unwrap(), "agent and user\n");
        assert_eq!(repository.read("created.txt").unwrap(), "agent and user\n");
        let kept: Vec<_> = changes
            .files
            .iter()
            .filter(|file| file.kept)
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(kept, ["created.txt", "overlap.txt"]);
    }

    #[test]
    fn files_that_only_changed_ignore_state_or_size_are_not_the_agents() {
        let repository = Repository::new();
        repository.write(".gitignore", "secret.env\n");
        repository.write("secret.env", "KEY=1\n");
        repository.write("notes.txt", "mine\n");
        repository.write("growing.log", "small");
        repository.write("big.log", &"x".repeat(MAX_UNTRACKED_FILE_BYTES as usize));
        std::thread::sleep(std::time::Duration::from_millis(20));
        let changes = repository.turn(|repository| {
            repository.write(".gitignore", "notes.txt\n");
            repository.write("made.txt", "new\n");
            repository.write(
                "growing.log",
                &"x".repeat(MAX_UNTRACKED_FILE_BYTES as usize),
            );
            repository.write("big.log", "small");
        });
        assert_eq!(paths(&changes), [".gitignore", "made.txt"]);
    }

    #[test]
    fn unsaved_and_shared_files_are_left_alone() {
        let repository = Repository::new();
        repository.write("unsaved.txt", "a\n");
        repository.write("shared.txt", "a\n");
        repository.write("agent.txt", "a\n");
        let mut changes = repository.turn(|repository| {
            for path in ["unsaved.txt", "shared.txt", "agent.txt", "user.txt"] {
                repository.write(path, "b\n");
            }
        });
        attribute_changes(
            &mut changes.files,
            &repository.root,
            true,
            TurnWriters {
                own: vec![repository.root.join("shared.txt")],
                others: vec![
                    repository.root.join("shared.txt"),
                    repository.root.join("user.txt"),
                ],
                other_chats: Vec::new(),
            },
        );
        assert_eq!(paths(&changes), ["agent.txt", "shared.txt", "unsaved.txt"]);
        let unsaved = HashSet::from_iter([repository.root.join("unsaved.txt")]);
        let kept = smol::block_on(repository.snapshots.apply(
            &mut changes,
            Direction::Undo,
            &unsaved,
        ))
        .unwrap();
        assert_eq!(kept, 1);
        assert_eq!(repository.read("agent.txt").unwrap(), "a\n");
        assert_eq!(repository.read("shared.txt").unwrap(), "b\n");
        assert_eq!(repository.read("unsaved.txt").unwrap(), "b\n");
    }

    #[test]
    fn a_file_replaced_by_a_folder_comes_back() {
        let repository = Repository::new();
        repository.write("tools.py", "one file\n");
        let mut changes = repository.turn(|repository| {
            std::fs::remove_file(repository.root.join("tools.py")).unwrap();
            repository.write("tools.py/main.py", "a folder now\n");
        });
        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert_eq!(repository.read("tools.py").unwrap(), "one file\n");
        assert_eq!(repository.apply(&mut changes, Direction::Redo), 0);
        assert_eq!(
            repository.read("tools.py/main.py").unwrap(),
            "a folder now\n"
        );
    }

    #[test]
    fn writes_after_the_agent_stopped_belong_to_its_next_turn() {
        let mut log = WriteLog::default();
        let started = Instant::now();
        let stopped = started + Duration::from_secs(1);
        log.turns.push(ActiveTurn {
            id: 1,
            chat: "chat".into(),
            cwd: PathBuf::new(),
            changes_files: true,
            started,
            ended: None,
        });
        for (path, at) in [
            ("this", started),
            ("next", stopped + Duration::from_secs(1)),
        ] {
            log.writes.push(Write {
                chat: Some("chat".into()),
                path: path.into(),
                at,
            });
        }
        let writers = log.end_turn(1, stopped);
        assert_eq!(writers.own, [PathBuf::from("this")]);
        assert_eq!(writers.others, [PathBuf::from("next")]);
        assert!(log.turns.is_empty() && log.writes.is_empty());
    }

    #[test]
    fn undo_keeps_the_project_folder() {
        let mut repository = Repository::new();
        let project = repository.root.join("apps/new");
        std::fs::create_dir_all(&project).unwrap();
        repository.snapshots.cwd = project.clone();
        let mut changes = repository
            .turn(|repository| repository.write("apps/new/src/main.rs", "fn main() {}\n"));
        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert!(!project.join("src").exists());
        assert!(project.exists());
    }

    #[cfg(unix)]
    #[test]
    fn unreadable_files_do_not_hide_the_others() {
        use std::os::unix::fs::PermissionsExt as _;
        let repository = Repository::new();
        repository.write("tracked.txt", "a\n");
        repository.write("edited.txt", "a\n");
        repository.git(&["add", "-A"]);
        repository.git(&["commit", "-qm", "start"]);
        repository.write("tracked.txt", "longer than before\n");
        repository.write("untracked.txt", "a\n");
        for path in ["tracked.txt", "untracked.txt"] {
            std::fs::set_permissions(
                repository.root.join(path),
                std::fs::Permissions::from_mode(0o000),
            )
            .unwrap();
        }
        let changes = repository.turn(|repository| repository.write("edited.txt", "b\n"));
        assert_eq!(paths(&changes), ["edited.txt"]);
    }

    #[test]
    fn snapshots_never_write_to_the_repository() {
        let repository = Repository::new();
        repository.write("a.txt", "a\n");
        repository.git(&["add", "-A"]);
        repository.git(&["commit", "-qm", "start"]);
        repository.git(&["config", "core.splitIndex", "true"]);
        repository.write("a.txt", "b\n");
        repository.write("b.txt", "b\n");
        repository.take();
        let shared_indexes = std::fs::read_dir(repository.root.join(".git"))
            .unwrap()
            .filter(|entry| {
                let name = entry.as_ref().unwrap().file_name();
                name.to_string_lossy().starts_with("sharedindex")
            })
            .count();
        assert_eq!(shared_indexes, 0);
    }

    #[cfg(unix)]
    #[test]
    fn links_and_executable_bits_come_back() {
        use std::os::unix::fs::PermissionsExt as _;
        let repository = Repository::new();
        repository.write("script.sh", "echo\n");
        let script = repository.root.join("script.sh");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let link = repository.root.join("link");
        std::os::unix::fs::symlink("script.sh", &link).unwrap();
        let mut changes = repository.turn(|repository| {
            std::fs::remove_file(&link).unwrap();
            repository.write("link", "a file now\n");
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o644)).unwrap();
        });
        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert_eq!(
            std::fs::read_link(&link).unwrap(),
            PathBuf::from("script.sh")
        );
        let mode = std::fs::metadata(&script).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }

    #[test]
    fn line_endings_survive_an_undo() {
        let repository = Repository::new();
        repository.git(&["config", "core.autocrlf", "true"]);
        repository.write("windows.txt", "a\r\nb\r\n");
        let mut changes =
            repository.turn(|repository| repository.write("windows.txt", "a\r\nc\r\n"));
        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert_eq!(repository.read("windows.txt").unwrap(), "a\r\nb\r\n");
    }

    #[test]
    fn folders_outside_a_repository_have_no_snapshot() {
        let directory = tempfile::tempdir().unwrap();
        let snapshots = Snapshots::new(
            "git".into(),
            directory.path().to_path_buf(),
            directory.path().join("x.snapshots"),
        );
        assert!(smol::block_on(snapshots.take()).unwrap().is_none());
    }

    #[test]
    fn a_rename_that_only_changes_case_is_never_undone() {
        let repository = Repository::new();
        repository.write("name.txt", "kept\n");
        let case_insensitive = repository.root.join("NAME.txt").exists();
        let mut changes = repository.turn(|repository| {
            std::fs::rename(
                repository.root.join("name.txt"),
                repository.root.join("Name.txt"),
            )
            .unwrap();
        });
        repository.apply(&mut changes, Direction::Undo);
        let name = if case_insensitive {
            "Name.txt"
        } else {
            "name.txt"
        };
        assert_eq!(repository.read(name).unwrap(), "kept\n");
    }

    #[test]
    fn files_of_a_repository_inside_the_project_are_not_the_agents() {
        let repository = Repository::new();
        repository.write("nested/mine.txt", "mine\n");
        repository.git(&["init", "-q", "nested"]);
        let changes = repository.turn(|repository| {
            std::fs::remove_dir_all(repository.root.join("nested/.git")).unwrap();
        });
        assert!(changes.files.is_empty(), "{:?}", changes.files);
    }

    #[test]
    fn files_nobody_named_are_locked_after_a_checkout() {
        let repository = Repository::new();
        repository.write("a.txt", "a\n");
        let mut changes = repository.turn(|repository| {
            repository.write("a.txt", "b\n");
            repository.write("b.txt", "b\n");
        });
        let own = vec![repository.root.join("a.txt")];
        attribute_changes(
            &mut changes.files,
            &repository.root,
            false,
            TurnWriters {
                own,
                ..Default::default()
            },
        );
        let flags: Vec<_> = changes
            .files
            .iter()
            .map(|file| (file.path.as_str(), file.locked, file.unsure))
            .collect();
        assert_eq!(flags, [("a.txt", false, false), ("b.txt", true, true)]);
    }

    #[test]
    fn files_stored_with_crlf_can_be_deleted_again() {
        let repository = Repository::new();
        repository.write("windows.txt", "a\r\nb\r\n");
        repository.git(&["add", "-A"]);
        repository.git(&["commit", "-qm", "start"]);
        repository.git(&["config", "core.autocrlf", "true"]);
        let mut changes = repository
            .turn(|repository| std::fs::remove_file(repository.root.join("windows.txt")).unwrap());
        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert_eq!(repository.read("windows.txt").unwrap(), "a\r\nb\r\n");
        assert_eq!(repository.apply(&mut changes, Direction::Redo), 0);
        assert_eq!(repository.read("windows.txt"), None);
    }

    #[test]
    fn plain_line_endings_survive_an_undo_with_autocrlf() {
        let repository = Repository::new();
        repository.git(&["config", "core.autocrlf", "true"]);
        repository.write("unix.txt", "a\nb\n");
        let mut changes = repository.turn(|repository| repository.write("unix.txt", "a\nc\n"));
        assert_eq!(repository.apply(&mut changes, Direction::Undo), 0);
        assert_eq!(repository.read("unix.txt").unwrap(), "a\nb\n");
    }
}
