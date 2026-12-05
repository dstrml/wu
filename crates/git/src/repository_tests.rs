use std::{
    ffi::{OsStr, OsString},
    fs,
};

use super::*;
use gpui::TestAppContext;

#[test]
fn test_create_ref_requires_ref_to_not_exist() {
    assert_eq!(
        RefEdit::Create {
            ref_name: "refs/tags/v1.0.0".to_string(),
            commit: "abcdef".to_string(),
        }
        .into_args(),
        ["update-ref", "refs/tags/v1.0.0", "abcdef", ""].map(OsString::from)
    );
}

#[test]
fn test_commit_hash_search_query_accepts_sha1_and_sha256_hashes() {
    assert_eq!(
        commit_hash_search_query("0123456789abcdef0123456789abcdef01234567"),
        Some("0123456789abcdef0123456789abcdef01234567")
    );
    assert_eq!(
        commit_hash_search_query(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
        ),
        Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
    );
    assert_eq!(
        commit_hash_search_query(
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef0"
        ),
        None
    );
}

fn disable_git_global_config() {
    unsafe {
        std::env::set_var("GIT_CONFIG_GLOBAL", "");
        std::env::set_var("GIT_CONFIG_SYSTEM", "");
    }
}

#[allow(clippy::disallowed_methods)]
#[track_caller]
fn git_command_output<I, S>(working_directory: &Path, arguments: I) -> String
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let output = std::process::Command::new("git")
        .args(arguments)
        .current_dir(working_directory)
        .env("GIT_CONFIG_GLOBAL", "")
        .env("GIT_CONFIG_SYSTEM", "")
        .env("GIT_AUTHOR_NAME", "test")
        .env("GIT_AUTHOR_EMAIL", "test@zed.dev")
        .env("GIT_COMMITTER_NAME", "test")
        .env("GIT_COMMITTER_EMAIL", "test@zed.dev")
        .output()
        .expect("failed to run git command");
    assert!(
        output.status.success(),
        "git command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .expect("git command output was not valid UTF-8")
        .trim()
        .to_string()
}

#[track_caller]
fn git_command<I, S>(working_directory: &Path, arguments: I)
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    git_command_output(working_directory, arguments);
}

fn git_init_repo(path: &Path) {
    fs::create_dir_all(path).expect("failed to create repo directory");
    git_command(path, ["init", "-b", "main"]);
}

fn clone_remote_repository_with_main_and_feature(temp_dir: &Path) -> (PathBuf, PathBuf) {
    let remote_directory = temp_dir.join("remote.git");
    let seed_directory = temp_dir.join("seed");
    let clone_directory = temp_dir.join("clone");

    git_command(
        temp_dir,
        [
            OsString::from("init"),
            OsString::from("--bare"),
            OsString::from("-b"),
            OsString::from("main"),
            remote_directory.as_os_str().into(),
        ],
    );
    git_init_repo(&seed_directory);
    fs::write(seed_directory.join("file.txt"), "main").unwrap();
    git_command(&seed_directory, ["add", "file.txt"]);
    git_command(&seed_directory, ["commit", "-m", "initial"]);
    git_command(&seed_directory, ["switch", "-c", "feature"]);
    fs::write(seed_directory.join("feature.txt"), "feature").unwrap();
    git_command(&seed_directory, ["add", "feature.txt"]);
    git_command(&seed_directory, ["commit", "-m", "feature"]);
    git_command(
        &seed_directory,
        [
            OsString::from("remote"),
            OsString::from("add"),
            OsString::from("origin"),
            remote_directory.as_os_str().into(),
        ],
    );
    git_command(&seed_directory, ["push", "-u", "origin", "main"]);
    git_command(&seed_directory, ["push", "-u", "origin", "feature"]);
    git_command(
        temp_dir,
        [
            OsString::from("clone"),
            remote_directory.as_os_str().into(),
            clone_directory.as_os_str().into(),
        ],
    );

    (remote_directory, clone_directory)
}

fn test_commit_envs() -> HashMap<String, String> {
    let mut env = checkpoint_author_envs();
    env.insert("GIT_ASKPASS".to_string(), "false".to_string());
    env
}

#[track_caller]
fn assert_same_path(left: impl AsRef<Path>, right: impl AsRef<Path>) {
    assert_eq!(
        fs::canonicalize(left.as_ref()).unwrap(),
        fs::canonicalize(right.as_ref()).unwrap()
    );
}

#[test]
fn test_untracked_file_diff_stat() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Mutex::new(UntrackedDiffStatCache::default());
    let stat = |name: &str| {
        smol::block_on(untracked_file_diff_stat(
            &repo_path(name),
            &dir.path().join(name),
            &cache,
            &mut UntrackedDiffStatBudget::per_scan(),
        ))
    };
    let lines = |added| Some(crate::status::DiffStat { added, deleted: 0 });

    fs::write(dir.path().join("no_newline.txt"), "bb").unwrap();
    fs::write(dir.path().join("newline.txt"), "a\nb\n").unwrap();
    fs::write(dir.path().join("empty.txt"), "").unwrap();
    fs::write(dir.path().join("binary.dat"), b"a\0b\n").unwrap();
    let mut late_nul = vec![b'\n'; BINARY_CHECK_LENGTH];
    late_nul.push(0);
    fs::write(dir.path().join("late_nul.txt"), &late_nul).unwrap();
    fs::write(
        dir.path().join("large.txt"),
        vec![b'\n'; MAX_UNTRACKED_DIFF_STAT_FILE_SIZE as usize + 1],
    )
    .unwrap();
    fs::create_dir(dir.path().join("subdir")).unwrap();

    assert_eq!(stat("no_newline.txt").unwrap(), lines(1));
    assert_eq!(stat("newline.txt").unwrap(), lines(2));
    assert_eq!(stat("empty.txt").unwrap(), lines(0));
    assert_eq!(stat("binary.dat").unwrap(), None);
    assert_eq!(
        stat("late_nul.txt").unwrap(),
        lines(BINARY_CHECK_LENGTH as u32 + 1)
    );
    assert_eq!(stat("large.txt").unwrap(), None);
    assert_eq!(stat("subdir").unwrap(), None);
    assert!(stat("missing.txt").is_err());

    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("newline.txt", dir.path().join("link")).unwrap();
        std::os::unix::fs::symlink("missing", dir.path().join("dangling")).unwrap();
        std::os::unix::fs::symlink("subdir", dir.path().join("dir_link")).unwrap();
        assert_eq!(stat("link").unwrap(), lines(1));
        assert_eq!(stat("dangling").unwrap(), lines(1));
        assert_eq!(stat("dir_link").unwrap(), lines(1));
    }
}

#[test]
fn test_untracked_file_diff_stat_cache_and_budget() {
    let dir = tempfile::tempdir().unwrap();
    let cache = Mutex::new(UntrackedDiffStatCache::default());
    let stat = |name: &str, budget: &mut UntrackedDiffStatBudget| {
        smol::block_on(untracked_file_diff_stat(
            &repo_path(name),
            &dir.path().join(name),
            &cache,
            budget,
        ))
        .unwrap()
    };
    let lines = |added| Some(crate::status::DiffStat { added, deleted: 0 });
    let mut budget = UntrackedDiffStatBudget { files: 2, bytes: 6 };

    fs::write(dir.path().join("first.txt"), "a\nb\n").unwrap();
    fs::write(dir.path().join("second.txt"), "a\n").unwrap();
    fs::write(dir.path().join("third.txt"), "a\n").unwrap();
    fs::write(dir.path().join("binary.dat"), b"a\0b\n").unwrap();

    assert_eq!(stat("first.txt", &mut budget), lines(2));
    assert_eq!(budget.files, 1);
    assert_eq!(budget.bytes, 2);

    cache
        .lock()
        .entries
        .get_mut(&repo_path("first.txt"))
        .unwrap()
        .diff_stat = lines(99);
    assert_eq!(stat("first.txt", &mut budget), lines(99));
    assert_eq!(budget.files, 1);
    assert_eq!(budget.bytes, 2);

    assert_eq!(stat("binary.dat", &mut budget), None);
    assert!(!cache.lock().entries.contains_key(&repo_path("binary.dat")));
    assert_eq!(budget.bytes, 2);

    assert_eq!(stat("second.txt", &mut budget), lines(1));
    assert_eq!(budget.files, 0);
    assert_eq!(stat("third.txt", &mut budget), None);
    assert!(!cache.lock().entries.contains_key(&repo_path("third.txt")));
    assert_eq!(stat("second.txt", &mut budget), lines(1));

    let mut budget = UntrackedDiffStatBudget::per_scan();
    assert_eq!(stat("third.txt", &mut budget), lines(1));
    assert_eq!(stat("binary.dat", &mut budget), None);
    assert!(cache.lock().entries.contains_key(&repo_path("binary.dat")));

    fs::write(dir.path().join("first.txt"), "a\nb\nc\n").unwrap();
    assert_eq!(stat("first.txt", &mut budget), lines(3));
}

#[gpui::test]
async fn test_diff_stats_caches_untracked_files(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    fs::write(repo_dir.path().join("tracked.txt"), "base\n").unwrap();
    git_command(repo_dir.path(), ["add", "tracked.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "base"]);
    fs::write(repo_dir.path().join("new.txt"), "a\nb\n").unwrap();
    fs::create_dir(repo_dir.path().join("dir")).unwrap();
    fs::write(repo_dir.path().join("dir/other.txt"), "a\n").unwrap();

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    let untracked_stats = |stats: crate::status::GitDiffStats| {
        stats
            .head_to_worktree
            .entries
            .iter()
            .map(|(path, stat)| (path.as_unix_str().to_string(), stat.added))
            .collect::<Vec<_>>()
    };
    let cached_paths = |repository: &RealGitRepository| {
        let mut paths = repository
            .untracked_diff_stat_cache
            .lock()
            .entries
            .keys()
            .map(|path| path.as_unix_str().to_string())
            .collect::<Vec<_>>();
        paths.sort();
        paths
    };

    assert_eq!(
        untracked_stats(repository.diff_stats(&[]).await.unwrap()),
        [("dir/other.txt".to_string(), 1), ("new.txt".to_string(), 2)]
    );
    assert_eq!(cached_paths(&repository), ["dir/other.txt", "new.txt"]);

    fs::remove_file(repo_dir.path().join("dir/other.txt")).unwrap();
    fs::write(repo_dir.path().join("new.txt"), "a\nb\nc\n").unwrap();
    assert!(untracked_stats(repository.diff_stats(&[repo_path("dir")]).await.unwrap()).is_empty());
    assert_eq!(cached_paths(&repository), ["new.txt"]);

    assert_eq!(
        untracked_stats(repository.diff_stats(&[]).await.unwrap()),
        [("new.txt".to_string(), 3)]
    );
    git_command(repo_dir.path(), ["add", "new.txt"]);
    repository.diff_stats(&[]).await.unwrap();
    assert_eq!(cached_paths(&repository), Vec::<String>::new());
}

#[gpui::test]
async fn test_real_git_repository_new_resolves_normal_repository_paths(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    assert_same_path(&repository.git_dir, repo_dir.path().join(".git"));
    assert_same_path(&repository.common_dir, repo_dir.path().join(".git"));
    assert_same_path(
        repository.working_directory.as_ref().unwrap(),
        repo_dir.path(),
    );
    assert_same_path(
        original_repo_path_from_common_dir(&repository.common_dir).unwrap(),
        repo_dir.path(),
    );
}

#[gpui::test]
async fn test_merge_base_worktree_diff_handles_recreated_index_deletion(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let file_path = repo_dir.path().join("file.txt");
    fs::write(&file_path, "base\n").unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "base"]);
    let base_oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD:file.txt"])
        .parse()
        .unwrap();

    fs::write(&file_path, "head\n").unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "head"]);
    git_command(repo_dir.path(), ["rm", "--cached", "file.txt"]);
    fs::write(&file_path, "base\n").unwrap();

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::MergeBaseWithWorktree {
                base: "HEAD^".into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::default(),
        }
    );

    fs::write(&file_path, "worktree\n").unwrap();
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::MergeBaseWithWorktree {
                base: "HEAD^".into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::from_iter([(
                RepoPath::new("file.txt").unwrap(),
                TreeDiffStatus::Modified { old: base_oid },
            )]),
        }
    );
}

#[gpui::test]
async fn test_checkout_files_from_index_keeps_staged_changes(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let file_path = repo_dir.path().join("file.txt");
    fs::write(&file_path, "head\n").unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "head"]);
    fs::write(&file_path, "staged\n").unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    fs::write(&file_path, "unstaged\n").unwrap();

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    let paths = vec![RepoPath::new("file.txt").unwrap()];

    repository
        .checkout_files(None, paths.clone(), Arc::default())
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&file_path).unwrap(), "staged\n");
    assert_eq!(
        git_command_output(repo_dir.path(), ["show", ":file.txt"]),
        "staged"
    );

    repository
        .checkout_files(Some("HEAD".into()), paths, Arc::default())
        .await
        .unwrap();
    assert_eq!(fs::read_to_string(&file_path).unwrap(), "head\n");
    assert_eq!(
        git_command_output(repo_dir.path(), ["show", ":file.txt"]),
        "head"
    );
}

#[gpui::test]
async fn test_merge_base_worktree_diff_handles_committed_deletion_recreated_on_disk(
    cx: &mut TestAppContext,
) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let file_path = repo_dir.path().join("file.txt");
    fs::write(&file_path, "base\n").unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "base"]);
    let base_oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD:file.txt"])
        .parse()
        .unwrap();

    git_command(repo_dir.path(), ["rm", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "delete"]);
    fs::write(&file_path, "base\n").unwrap();

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::MergeBaseWithWorktree {
                base: "HEAD^".into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::default(),
        }
    );

    fs::write(&file_path, "worktree\n").unwrap();
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::MergeBaseWithWorktree {
                base: "HEAD^".into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::from_iter([(
                RepoPath::new("file.txt").unwrap(),
                TreeDiffStatus::Modified { old: base_oid },
            )]),
        }
    );
}

#[cfg(unix)]
#[gpui::test]
async fn test_merge_base_worktree_diff_handles_recreated_symlink(cx: &mut TestAppContext) {
    use std::os::unix::fs::symlink;

    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let file_path = repo_dir.path().join("file.txt");
    symlink("base-target", &file_path).unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "base"]);
    let base_oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD:file.txt"])
        .parse()
        .unwrap();

    fs::remove_file(&file_path).unwrap();
    symlink("head-target", &file_path).unwrap();
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "head"]);
    git_command(repo_dir.path(), ["rm", "--cached", "file.txt"]);
    fs::remove_file(&file_path).unwrap();
    symlink("base-target", &file_path).unwrap();

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::MergeBaseWithWorktree {
                base: "HEAD^".into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::default(),
        }
    );

    fs::remove_file(&file_path).unwrap();
    fs::write(&file_path, "base-target").unwrap();
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::MergeBaseWithWorktree {
                base: "HEAD^".into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::from_iter([(
                RepoPath::new("file.txt").unwrap(),
                TreeDiffStatus::Modified { old: base_oid },
            )]),
        }
    );
}

#[gpui::test]
async fn test_diff_tree_lists_root_commit_files_against_empty_tree(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    fs::create_dir(repo_dir.path().join("src")).unwrap();
    fs::write(repo_dir.path().join("README.md"), "readme\n").unwrap();
    fs::write(repo_dir.path().join("src/main.rs"), "fn main() {}\n").unwrap();
    git_command(repo_dir.path(), ["add", "."]);
    git_command(repo_dir.path(), ["commit", "-m", "root"]);
    let root_sha: Oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD"])
        .parse()
        .unwrap();

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    assert!(
        repository
            .diff_tree(DiffTreeType::Since {
                base: format!("{root_sha}^").into(),
                head: root_sha.to_string().into(),
            })
            .await
            .is_err()
    );
    assert_eq!(
        repository
            .diff_tree(DiffTreeType::Since {
                base: root_sha.empty_tree_id().into(),
                head: root_sha.to_string().into(),
            })
            .await
            .unwrap(),
        TreeDiff {
            entries: HashMap::from_iter([
                (repo_path("README.md"), TreeDiffStatus::Added),
                (repo_path("src/main.rs"), TreeDiffStatus::Added),
            ]),
        }
    );
}

#[gpui::test]
async fn test_load_commit_with_type_changed_file(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().expect("failed to create temporary repository");
    git_init_repo(repo_dir.path());
    fs::write(repo_dir.path().join("file.txt"), "regular contents\n")
        .expect("failed to write regular file");
    git_command(repo_dir.path(), ["add", "file.txt"]);
    git_command(repo_dir.path(), ["commit", "-m", "initial"]);

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .expect("failed to open repository");
    fs::write(repo_dir.path().join("file.txt"), "target").expect("failed to write symlink target");

    let symlink_blob = repository
        .git_binary()
        .run(&["hash-object", "-w", "file.txt"])
        .await
        .expect("failed to write symlink blob");
    git_command(
        repo_dir.path(),
        [
            OsString::from("update-index"),
            OsString::from("--cacheinfo"),
            OsString::from("120000"),
            OsString::from(symlink_blob),
            OsString::from("file.txt"),
        ],
    );
    git_command(repo_dir.path(), ["commit", "-m", "type change"]);

    let commit_diff = repository
        .load_commit("HEAD".to_string(), false, cx.to_async())
        .await
        .expect("failed to load type-changed commit");
    assert_eq!(commit_diff.files.len(), 1);

    let file = commit_diff
        .files
        .first()
        .expect("type-changed file should be present");
    assert_eq!(file.path.as_unix_str(), "file.txt");
    assert_eq!(
        file.old_content.as_deref(),
        Some(b"regular contents\n".as_slice())
    );
    assert_eq!(file.new_content.as_deref(), Some(b"target".as_slice()));
    assert_eq!(file.status(), CommitFileStatus::Modified);
}

#[gpui::test]
async fn test_load_commit_with_gitlink_changes(cx: &mut TestAppContext) {
    const FIRST_SUBMODULE_COMMIT: &str = "1111111111111111111111111111111111111111";
    const SECOND_SUBMODULE_COMMIT: &str = "2222222222222222222222222222222222222222";

    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().expect("failed to create temporary repository");
    git_init_repo(repo_dir.path());
    fs::write(repo_dir.path().join("README.md"), "parent repository\n")
        .expect("failed to write regular file");
    git_command(repo_dir.path(), ["add", "README.md"]);
    git_command(
        repo_dir.path(),
        [
            "update-index",
            "--add",
            "--cacheinfo",
            crate::commit::GITLINK_MODE,
            FIRST_SUBMODULE_COMMIT,
            "modules/example",
        ],
    );
    git_command(repo_dir.path(), ["commit", "-m", "add submodule"]);

    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .expect("failed to open repository");

    let commit_diff = repository
        .load_commit("HEAD".to_string(), false, cx.to_async())
        .await
        .expect("failed to load commit that adds a gitlink");
    assert_eq!(commit_diff.files.len(), 2);
    let gitlink = commit_diff
        .files
        .iter()
        .find(|file| file.path.as_unix_str() == "modules/example")
        .expect("gitlink should be present alongside the regular file");
    assert_eq!(gitlink.status(), CommitFileStatus::Added);
    assert_eq!(gitlink.old_content, None);
    assert_eq!(
        gitlink.new_content.as_deref(),
        Some(b"Subproject commit 1111111111111111111111111111111111111111\n".as_slice())
    );
    assert!(!gitlink.is_binary);

    git_command(
        repo_dir.path(),
        [
            "update-index",
            "--cacheinfo",
            crate::commit::GITLINK_MODE,
            SECOND_SUBMODULE_COMMIT,
            "modules/example",
        ],
    );
    git_command(repo_dir.path(), ["commit", "-m", "update submodule"]);

    let commit_diff = repository
        .load_commit("HEAD".to_string(), false, cx.to_async())
        .await
        .expect("failed to load commit that updates a gitlink");
    let [gitlink] = commit_diff.files.as_slice() else {
        panic!("expected one updated gitlink");
    };
    assert_eq!(gitlink.status(), CommitFileStatus::Modified);
    assert_eq!(
        gitlink.old_content.as_deref(),
        Some(b"Subproject commit 1111111111111111111111111111111111111111\n".as_slice())
    );
    assert_eq!(
        gitlink.new_content.as_deref(),
        Some(b"Subproject commit 2222222222222222222222222222222222222222\n".as_slice())
    );
    assert!(!gitlink.is_binary);

    git_command(repo_dir.path(), ["rm", "--cached", "modules/example"]);
    git_command(repo_dir.path(), ["commit", "-m", "remove submodule"]);

    let commit_diff = repository
        .load_commit("HEAD".to_string(), false, cx.to_async())
        .await
        .expect("failed to load commit that deletes a gitlink");
    let [gitlink] = commit_diff.files.as_slice() else {
        panic!("expected one deleted gitlink");
    };
    assert_eq!(gitlink.status(), CommitFileStatus::Deleted);
    assert_eq!(
        gitlink.old_content.as_deref(),
        Some(b"Subproject commit 2222222222222222222222222222222222222222\n".as_slice())
    );
    assert_eq!(gitlink.new_content, None);
    assert!(!gitlink.is_binary);
}

#[gpui::test]
async fn test_load_commit_shallow_boundary(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let source_dir = tempfile::tempdir().expect("failed to create source repository");
    git_init_repo(source_dir.path());
    fs::write(source_dir.path().join("a.txt"), "one\n").expect("failed to write a.txt");
    git_command(source_dir.path(), ["add", "a.txt"]);
    git_command(source_dir.path(), ["commit", "-m", "first"]);
    fs::write(source_dir.path().join("a.txt"), "two\n").expect("failed to update a.txt");
    fs::write(source_dir.path().join("b.txt"), "new\n").expect("failed to write b.txt");
    git_command(source_dir.path(), ["add", "a.txt", "b.txt"]);
    git_command(source_dir.path(), ["commit", "-m", "second"]);

    let clone_dir = tempfile::tempdir().expect("failed to create clone directory");
    git_command(
        clone_dir.path(),
        [
            "clone".to_string(),
            "--depth=1".to_string(),
            format!("file://{}", source_dir.path().display()),
            "shallow".to_string(),
        ],
    );

    let repository = RealGitRepository::new(
        &clone_dir.path().join("shallow").join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .expect("failed to open shallow repository");

    let commit_diff = repository
        .load_commit("HEAD".to_string(), false, cx.to_async())
        .await
        .expect("failed to load boundary commit");
    assert!(commit_diff.is_shallow_boundary);
    assert_eq!(commit_diff.files.len(), 0);

    let commit_diff = repository
        .load_commit("HEAD".to_string(), true, cx.to_async())
        .await
        .expect("failed to load boundary commit snapshot");
    assert!(!commit_diff.is_shallow_boundary);
    let files = commit_diff
        .files
        .iter()
        .map(|file| {
            (
                file.path.as_unix_str().to_owned(),
                file.old_content.clone(),
                file.status(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        files,
        vec![
            ("a.txt".to_string(), None, CommitFileStatus::Added),
            ("b.txt".to_string(), None, CommitFileStatus::Added),
        ]
    );

    let source_repository = RealGitRepository::new(
        &source_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .expect("failed to open source repository");
    let commit_diff = source_repository
        .load_commit("HEAD~1".to_string(), false, cx.to_async())
        .await
        .expect("failed to load root commit");
    assert!(!commit_diff.is_shallow_boundary);
    assert_eq!(commit_diff.files.len(), 1);
}

#[gpui::test]
async fn test_check_access(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    let repository = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    assert!(repository.check_access().await.is_err());
    git_init_repo(repo_dir.path());
    assert!(repository.check_access().await.is_ok());
}

#[gpui::test]
async fn test_real_git_repository_new_resolves_linked_worktree_paths(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo");
    let worktree_dir = temp_dir.path().join("worktree");
    git_init_repo(&repo_dir);
    fs::write(repo_dir.join("file.txt"), "initial").unwrap();
    git_command(&repo_dir, ["add", "file.txt"]);
    git_command(&repo_dir, ["commit", "-m", "initial"]);
    git_command(
        &repo_dir,
        [
            OsString::from("worktree"),
            OsString::from("add"),
            OsString::from("-b"),
            OsString::from("feature"),
            worktree_dir.as_os_str().into(),
        ],
    );

    let repository = RealGitRepository::new(
        &worktree_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    assert_same_path(
        repository.working_directory.as_ref().unwrap(),
        &worktree_dir,
    );
    assert_same_path(&repository.common_dir, repo_dir.join(".git"));
    assert_same_path(
        original_repo_path_from_common_dir(&repository.common_dir).unwrap(),
        repo_dir,
    );
}

#[gpui::test]
async fn test_real_git_repository_new_supports_bare_repositories(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo.git");
    git_command(
        temp_dir.path(),
        [
            OsString::from("init"),
            OsString::from("--bare"),
            repo_dir.as_os_str().into(),
        ],
    );

    let repository =
        RealGitRepository::new(&repo_dir, None, Some("git".into()), cx.executor()).unwrap();

    assert_same_path(&repository.git_dir, &repo_dir);
    assert_same_path(&repository.common_dir, &repo_dir);
    assert_eq!(repository.working_directory, None);
    assert_same_path(repository.main_repository_path(), &repo_dir);
    assert_eq!(
        repository
            .git_binary()
            .run(&["rev-parse", "--is-bare-repository"])
            .await
            .unwrap(),
        "true"
    );
}

#[gpui::test]
async fn test_change_branch_creates_local_tracking_branch_from_remote(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let (_remote_directory, clone_directory) =
        clone_remote_repository_with_main_and_feature(temp_dir.path());

    let repository = RealGitRepository::new(
        &clone_directory.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    let git = repository.git_binary_in_worktree().unwrap();
    assert!(
        git.run(&[
            "show-ref",
            "--verify",
            "--quiet",
            "refs/remotes/origin/feature"
        ])
        .await
        .is_ok()
    );
    assert!(
        git.run(&["show-ref", "--verify", "--quiet", "refs/heads/feature"])
            .await
            .is_err()
    );

    repository
        .change_branch("origin/feature".to_string())
        .await
        .unwrap();

    let git = repository.git_binary_in_worktree().unwrap();
    assert_eq!(
        git.run(&["branch", "--show-current"]).await.unwrap(),
        "feature"
    );
    assert_eq!(
        git.run(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}",])
            .await
            .unwrap(),
        "origin/feature"
    );

    git.run(&["checkout", "main"]).await.unwrap();
    git.run(&["branch", "--unset-upstream", "feature"])
        .await
        .unwrap();

    repository
        .change_branch("origin/feature".to_string())
        .await
        .unwrap();

    let git = repository.git_binary_in_worktree().unwrap();
    assert_eq!(
        git.run(&["branch", "--show-current"]).await.unwrap(),
        "feature"
    );
    assert_eq!(
        git.run(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}",])
            .await
            .unwrap(),
        "origin/feature"
    );
}

#[gpui::test]
async fn test_change_branch_resolves_remote_head_to_tracking_branch(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let (_remote_directory, clone_directory) =
        clone_remote_repository_with_main_and_feature(temp_dir.path());

    let repository = RealGitRepository::new(
        &clone_directory.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    let git = repository.git_binary_in_worktree().unwrap();
    git.run(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/feature",
    ])
    .await
    .unwrap();
    assert_eq!(
        git.run(&["symbolic-ref", "refs/remotes/origin/HEAD"])
            .await
            .unwrap(),
        "refs/remotes/origin/feature"
    );
    assert!(
        git.run(&["show-ref", "--verify", "--quiet", "refs/heads/feature"])
            .await
            .is_err()
    );

    repository
        .change_branch("origin/HEAD".to_string())
        .await
        .unwrap();

    let git = repository.git_binary_in_worktree().unwrap();
    assert_eq!(
        git.run(&["branch", "--show-current"]).await.unwrap(),
        "feature"
    );
    assert_eq!(
        git.run(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}",])
            .await
            .unwrap(),
        "origin/feature"
    );
}

#[gpui::test]
async fn test_change_branch_resolves_non_origin_remote_head(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let (remote_directory, clone_directory) =
        clone_remote_repository_with_main_and_feature(temp_dir.path());

    git_command(
        &clone_directory,
        [
            OsString::from("remote"),
            OsString::from("add"),
            OsString::from("upstream"),
            remote_directory.as_os_str().into(),
        ],
    );
    git_command(&clone_directory, ["fetch", "upstream"]);

    let repository = RealGitRepository::new(
        &clone_directory.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    let git = repository.git_binary_in_worktree().unwrap();
    git.run(&[
        "symbolic-ref",
        "refs/remotes/upstream/HEAD",
        "refs/remotes/upstream/main",
    ])
    .await
    .unwrap();
    git.run(&["checkout", "-b", "scratch"]).await.unwrap();

    repository
        .change_branch("upstream/HEAD".to_string())
        .await
        .unwrap();

    let git = repository.git_binary_in_worktree().unwrap();
    assert_eq!(
        git.run(&["branch", "--show-current"]).await.unwrap(),
        "main"
    );
    assert_eq!(
        git.run(&["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}",])
            .await
            .unwrap(),
        "upstream/main"
    );
}

#[gpui::test]
fn test_real_git_repository_new_rejects_malformed_git_file(cx: &mut TestAppContext) {
    disable_git_global_config();

    let temp_dir = tempfile::tempdir().unwrap();
    let worktree_dir = temp_dir.path().join("worktree");
    fs::create_dir_all(&worktree_dir).unwrap();
    fs::write(worktree_dir.join(".git"), "not a gitdir file\n").unwrap();

    let error = match RealGitRepository::new(
        &worktree_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    ) {
        Ok(_) => panic!("malformed .git file should be rejected"),
        Err(error) => error,
    };

    assert!(
        error
            .to_string()
            .contains("expected .git file to start with 'gitdir: '"),
        "unexpected error: {error:#}"
    );
}

#[test]
fn test_initial_graph_commit_data_tag_names() {
    let commit = InitialGraphCommitData {
        sha: Oid::from_bytes(&[0; 20]).unwrap(),
        parents: SmallVec::new(),
        ref_names: vec![
            SharedString::from("HEAD -> main"),
            SharedString::from("origin/main"),
            SharedString::from("tag: v1.0.0"),
            SharedString::from("tag: v1.1.0"),
            SharedString::from("tag: "),
            SharedString::from("refs/heads/feature"),
        ],
    };

    assert_eq!(commit.tag_names(), ["v1.0.0", "v1.1.0"]);
}

#[test]
fn test_parse_file_history_changed_files_output() {
    let queried_paths = vec![
        RepoPath::new("src/a.rs").unwrap(),
        RepoPath::new("src/b.rs").unwrap(),
    ];
    let output = concat!(
        "\x1e1111111111111111111111111111111111111111\0\nsrc/a.rs\0src/shared.rs\0",
        "\x1e2222222222222222222222222222222222222222\0\nsrc/b.rs\0src/shared.rs\0",
        "\x1e3333333333333333333333333333333333333333\0\nsrc/a.rs\0src/b.rs\0src/shared.rs\0",
    );

    let histories =
        parse_file_history_changed_files_output(output, &queried_paths, &HashSet::default());

    assert_eq!(histories.len(), 2);
    assert_eq!(
        histories[0].file_sets,
        vec![
            vec![
                RepoPath::new("src/a.rs").unwrap(),
                RepoPath::new("src/shared.rs").unwrap(),
            ],
            vec![
                RepoPath::new("src/a.rs").unwrap(),
                RepoPath::new("src/b.rs").unwrap(),
                RepoPath::new("src/shared.rs").unwrap(),
            ],
        ]
    );
    assert_eq!(
        histories[1].file_sets,
        vec![
            vec![
                RepoPath::new("src/b.rs").unwrap(),
                RepoPath::new("src/shared.rs").unwrap(),
            ],
            vec![
                RepoPath::new("src/a.rs").unwrap(),
                RepoPath::new("src/b.rs").unwrap(),
                RepoPath::new("src/shared.rs").unwrap(),
            ],
        ]
    );
}

#[test]
fn test_parse_file_history_changed_files_output_skips_shallow_boundary() {
    let queried_paths = vec![RepoPath::new("src/a.rs").unwrap()];
    let output = concat!(
        "\x1e1111111111111111111111111111111111111111\0\nsrc/a.rs\0src/shared.rs\0",
        "\x1e2222222222222222222222222222222222222222\0\nsrc/a.rs\0src/b.rs\0src/shared.rs\0",
    );
    let shallow_boundary_oids =
        HashSet::from_iter(["2222222222222222222222222222222222222222".to_string()]);

    let histories =
        parse_file_history_changed_files_output(output, &queried_paths, &shallow_boundary_oids);

    assert_eq!(histories.len(), 1);
    assert_eq!(
        histories[0].file_sets,
        vec![vec![
            RepoPath::new("src/a.rs").unwrap(),
            RepoPath::new("src/shared.rs").unwrap(),
        ]]
    );
}

#[test]
fn test_parse_initial_graph_output_filters_graft_decorations() {
    let line = "0f36a166633a057bf7dd660508d237cad2606cab\x00\x00grafted, HEAD -> refs/heads/main, refs/remotes/origin/main";
    let commits = parse_initial_graph_output([line].into_iter());
    assert_eq!(commits.len(), 1);
    assert_eq!(commits[0].parents.len(), 0);
    assert_eq!(
        commits[0].ref_names,
        vec![
            SharedString::from("HEAD -> refs/heads/main"),
            SharedString::from("refs/remotes/origin/main"),
        ]
    );
}

#[gpui::test]
async fn test_initial_graph_data_accepts_sha_log_source(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();

    git_init_repo(repo_dir.path());
    fs::write(repo_dir.path().join("file"), "initial").unwrap();
    git_command(repo_dir.path(), ["add", "file"]);
    git_command(repo_dir.path(), ["commit", "-m", "Initial commit"]);

    let commit_sha: Oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD"])
        .parse()
        .unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let (request_tx, request_rx) = async_channel::unbounded();

    repo.initial_graph_data(LogSource::Sha(commit_sha), LogOrder::DateOrder, request_tx)
        .await
        .unwrap();

    let graph_data = request_rx.recv().await.unwrap();
    assert_eq!(graph_data.len(), 1);
    assert_eq!(graph_data[0].sha, commit_sha);
}

/// A branch whose name also names a path in the working tree - `docs/rewrite` in a
/// repository that also has a `docs/rewrite` directory - made git reject the revision
/// as ambiguous, so the git panel's History tab reported "Failed to load commit
/// history" and commit search silently returned nothing.
#[gpui::test]
async fn test_initial_graph_data_with_branch_named_after_a_path(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();

    git_init_repo(repo_dir.path());
    fs::create_dir_all(repo_dir.path().join("docs/rewrite")).unwrap();
    fs::write(repo_dir.path().join("docs/rewrite/notes.md"), "notes").unwrap();
    git_command(repo_dir.path(), ["add", "."]);
    git_command(repo_dir.path(), ["commit", "-m", "Add rewrite notes"]);
    git_command(repo_dir.path(), ["checkout", "-b", "docs/rewrite"]);

    let commit_sha: Oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD"])
        .parse()
        .unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let (request_tx, request_rx) = async_channel::unbounded();

    repo.initial_graph_data(
        LogSource::Branch("docs/rewrite".into()),
        LogOrder::DateOrder,
        request_tx,
    )
    .await
    .unwrap();

    let graph_data = request_rx.recv().await.unwrap();
    assert_eq!(graph_data.len(), 1);
    assert_eq!(graph_data[0].sha, commit_sha);
}

/// The branch diff passes the base ref straight to `git diff`, so a branch named after
/// a path in the working tree broke it the same way. `git diff` takes the same `--`
/// terminator, so the base ref is terminated like the log sources are.
#[gpui::test]
async fn test_merge_base_worktree_diff_with_branch_named_after_a_path(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();

    git_init_repo(repo_dir.path());
    fs::create_dir_all(repo_dir.path().join("docs/rewrite")).unwrap();
    let notes_path = repo_dir.path().join("docs/rewrite/notes.md");
    fs::write(&notes_path, "notes\n").unwrap();
    git_command(repo_dir.path(), ["add", "."]);
    git_command(repo_dir.path(), ["commit", "-m", "Add rewrite notes"]);
    git_command(repo_dir.path(), ["checkout", "-b", "docs/rewrite"]);

    let base_oid: Oid =
        git_command_output(repo_dir.path(), ["rev-parse", "HEAD:docs/rewrite/notes.md"])
            .parse()
            .unwrap();

    fs::write(&notes_path, "edited\n").unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let diff = repo
        .diff_tree(DiffTreeType::MergeBaseWithWorktree {
            base: "docs/rewrite".into(),
        })
        .await
        .unwrap();

    assert_eq!(
        diff,
        TreeDiff {
            entries: HashMap::from_iter([(
                RepoPath::new("docs/rewrite/notes.md").unwrap(),
                TreeDiffStatus::Modified { old: base_oid },
            )]),
        }
    );
}

/// `show` takes the revision the user typed in the "open commit by ref" input, so a
/// branch named after a path in the working tree reaches git unqualified there too.
#[gpui::test]
async fn test_show_with_branch_named_after_a_path(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();

    git_init_repo(repo_dir.path());
    fs::create_dir_all(repo_dir.path().join("docs/rewrite")).unwrap();
    fs::write(repo_dir.path().join("docs/rewrite/notes.md"), "notes").unwrap();
    git_command(repo_dir.path(), ["add", "."]);
    git_command(repo_dir.path(), ["commit", "-m", "Add rewrite notes"]);
    git_command(repo_dir.path(), ["checkout", "-b", "docs/rewrite"]);

    let commit_sha: Oid = git_command_output(repo_dir.path(), ["rev-parse", "HEAD"])
        .parse()
        .unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let details = repo.show("docs/rewrite".to_string()).await.unwrap();
    assert_eq!(details.sha.as_ref(), commit_sha.to_string());
}

#[test]
fn test_log_source_terminates_revisions() {
    // Every revision-taking source has to end the revision list, or git cannot tell a
    // branch name from an identically named path. `Path` is the exception: it states
    // the separator itself, before the path it is passing.
    for source in [
        LogSource::All,
        LogSource::Branch("docs/rewrite".into()),
        LogSource::Sha(Oid::from_str("0000000000000000000000000000000000000000").unwrap()),
    ] {
        let args = source.get_args();
        assert_eq!(
            args.last().map(|arg| arg.as_ref()),
            Some("--"),
            "{source:?} must terminate its revisions"
        );
    }

    let path_source = LogSource::Path(RepoPath::new("docs/rewrite").unwrap());
    let path_args = path_source.get_args();
    assert_eq!(
        path_args.iter().filter(|arg| arg.as_ref() == "--").count(),
        1,
        "Path states the separator itself and must not gain a second one"
    );
}

#[gpui::test]
async fn test_build_command_untrusted_includes_both_safety_args(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        false,
    );
    let output = git
        .build_command(&["version"])
        .output()
        .await
        .expect("git version should succeed");
    assert!(output.status.success());

    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        false,
    );
    let output = git
        .build_command(&["config", "--get", "core.fsmonitor"])
        .output()
        .await
        .expect("git config should run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        "false",
        "fsmonitor should be disabled for untrusted repos"
    );

    git_init_repo(dir.path());
    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        false,
    );
    let output = git
        .build_command(&["config", "--get", "core.hooksPath"])
        .output()
        .await
        .expect("git config should run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        "/dev/null",
        "hooksPath should be /dev/null for untrusted repos"
    );
}

#[gpui::test]
async fn test_build_command_trusted_only_disables_fsmonitor(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    git_init_repo(dir.path());

    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        true,
    );
    let output = git
        .build_command(&["config", "--get", "core.fsmonitor"])
        .output()
        .await
        .expect("git config should run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        "false",
        "fsmonitor should be disabled even for trusted repos"
    );

    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        true,
    );
    let output = git
        .build_command(&["config", "--get", "core.hooksPath"])
        .output()
        .await
        .expect("git config should run");
    assert!(
        !output.status.success(),
        "hooksPath should NOT be overridden for trusted repos"
    );
}

#[gpui::test]
async fn test_build_command_disables_log_show_signature(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let dir = tempfile::tempdir().unwrap();
    git_init_repo(dir.path());

    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        true,
    );
    let output = git
        .build_command(&["config", "--get", "log.showSignature"])
        .output()
        .await
        .expect("git config should run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        "false",
        "log.showSignature should be disabled for trusted repos"
    );

    let git = GitBinary::new(
        PathBuf::from("git"),
        dir.path().to_path_buf(),
        dir.path().join(".git"),
        cx.executor(),
        false,
    );
    let output = git
        .build_command(&["config", "--get", "log.showSignature"])
        .output()
        .await
        .expect("git config should run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(
        stdout.trim(),
        "false",
        "log.showSignature should be disabled for untrusted repos"
    );
}

#[gpui::test]
async fn test_path_for_index_id_uses_real_git_directory(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let working_directory = PathBuf::from("/code/worktree");
    let git_directory = PathBuf::from("/code/repo/.git/modules/worktree");
    let git = GitBinary::new(
        PathBuf::from("git"),
        working_directory,
        git_directory.clone(),
        cx.executor(),
        false,
    );

    let path = git.path_for_index_id(Uuid::nil());

    assert_eq!(
        path,
        git_directory.join(format!("index-{}.tmp", Uuid::nil()))
    );
}

#[gpui::test]
async fn test_checkpoint_basic(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();

    git_init_repo(repo_dir.path());
    let file_path = repo_dir.path().join("file");
    smol::fs::write(&file_path, "initial").await.unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    repo.stage_paths(vec![repo_path("file")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    smol::fs::write(&file_path, "modified before checkpoint")
        .await
        .unwrap();
    smol::fs::write(repo_dir.path().join("new_file_before_checkpoint"), "1")
        .await
        .unwrap();
    let checkpoint = repo.checkpoint().await.unwrap();

    // Ensure the user can't see any branches after creating a checkpoint.
    assert_eq!(repo.branches().await.unwrap().branches.len(), 1);

    smol::fs::write(&file_path, "modified after checkpoint")
        .await
        .unwrap();
    repo.stage_paths(vec![repo_path("file")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Commit after checkpoint".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    smol::fs::remove_file(repo_dir.path().join("new_file_before_checkpoint"))
        .await
        .unwrap();
    smol::fs::write(repo_dir.path().join("new_file_after_checkpoint"), "2")
        .await
        .unwrap();

    // Ensure checkpoint stays alive even after a Git GC.
    repo.gc().await.unwrap();
    repo.restore_checkpoint(checkpoint.clone()).await.unwrap();

    assert_eq!(
        smol::fs::read_to_string(&file_path).await.unwrap(),
        "modified before checkpoint"
    );
    assert_eq!(
        smol::fs::read_to_string(repo_dir.path().join("new_file_before_checkpoint"))
            .await
            .unwrap(),
        "1"
    );
    // See TODO above
    // assert_eq!(
    //     smol::fs::read_to_string(repo_dir.path().join("new_file_after_checkpoint"))
    //         .await
    //         .ok(),
    //     None
    // );
}

#[gpui::test]
async fn test_merge_cherry_pick_and_abort(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    let dir = repo_dir.path();
    git_init_repo(dir);
    let commit_file = |name: &str, contents: &str| {
        fs::write(dir.join(name), contents).unwrap();
        git_command(dir, ["add", name]);
        git_command(dir, ["commit", "-m", name]);
    };
    commit_file("shared", "base\n");
    git_command(dir, ["switch", "-c", "feature"]);
    commit_file("shared", "feature\n");
    commit_file("extra", "extra\n");
    let extra_commit = git_command_output(dir, ["rev-parse", "HEAD"])
        .trim()
        .to_string();
    git_command(dir, ["switch", "-c", "clean", "main"]);
    commit_file("clean", "clean\n");
    git_command(dir, ["switch", "main"]);
    commit_file("shared", "main\n");

    let repo =
        RealGitRepository::new(&dir.join(".git"), None, Some("git".into()), cx.executor()).unwrap();
    let env = Arc::new(test_commit_envs());

    let outcome = repo.cherry_pick(extra_commit.clone(), env.clone()).await;
    assert_eq!(outcome.unwrap(), MergeOutcome::Completed);
    assert_eq!(fs::read_to_string(dir.join("extra")).unwrap(), "extra\n");

    repo.cherry_pick(extra_commit.clone(), env.clone())
        .await
        .expect_err("picking a commit whose changes are already applied should fail");
    assert!(!dir.join(".git/CHERRY_PICK_HEAD").exists());
    repo.cherry_pick("HEAD~1".into(), env.clone())
        .await
        .expect_err("picking a commit already on the branch should fail");

    let outcome = repo.merge("clean".into(), env.clone()).await;
    assert_eq!(outcome.unwrap(), MergeOutcome::Completed);
    assert_eq!(fs::read_to_string(dir.join("clean")).unwrap(), "clean\n");
    let outcome = repo.merge("clean".into(), env.clone()).await;
    assert_eq!(outcome.unwrap(), MergeOutcome::AlreadyUpToDate);

    let outcome = repo.merge("feature".into(), env.clone()).await;
    assert_eq!(outcome.unwrap(), MergeOutcome::StoppedOnConflicts);
    assert!(dir.join(".git/MERGE_HEAD").exists());

    fs::write(dir.join("shared"), "resolved\n").unwrap();
    git_command(dir, ["add", "shared"]);
    repo.cherry_pick(extra_commit, env.clone())
        .await
        .expect_err("a merge in progress should block cherry-picking");
    repo.merge("clean".into(), env.clone())
        .await
        .expect_err("a merge in progress should block merging");
    assert!(dir.join(".git/MERGE_HEAD").exists());
    assert_eq!(
        fs::read_to_string(dir.join("shared")).unwrap(),
        "resolved\n"
    );

    repo.abort_merge(env.clone()).await.unwrap();
    assert!(!dir.join(".git/MERGE_HEAD").exists());
    assert_eq!(fs::read_to_string(dir.join("shared")).unwrap(), "main\n");
    repo.abort_merge(env.clone())
        .await
        .expect_err("aborting with nothing in progress should fail");

    git_command(dir, ["switch", "-c", "late", "main~3"]);
    commit_file("late", "late\n");
    git_command(dir, ["switch", "main"]);
    git_command(dir, ["config", "branch.main.mergeOptions", "--no-commit"]);
    let outcome = repo.merge("late".into(), env.clone()).await;
    assert_eq!(outcome.unwrap(), MergeOutcome::ReadyToCommit);
    assert!(dir.join(".git/MERGE_HEAD").exists());
    repo.abort_merge(env).await.unwrap();
}

#[gpui::test]
async fn test_squash_commits(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    let dir = repo_dir.path();
    git_init_repo(dir);
    let commit_file = |name: &str, contents: &str, message: &str| {
        fs::write(dir.join(name), contents).unwrap();
        git_command(dir, ["add", name]);
        git_command(dir, ["commit", "-m", message]);
    };
    let rev = |revision: &str| {
        git_command_output(dir, ["rev-parse", revision])
            .trim()
            .to_string()
    };
    commit_file("a", "1", "first");
    commit_file("a", "2", "second");
    commit_file("b", "1", "third");
    commit_file("a", "3", "fourth");
    let head_tree = rev("HEAD^{tree}");
    fs::write(dir.join("a"), "uncommitted").unwrap();

    let repo =
        RealGitRepository::new(&dir.join(".git"), None, Some("git".into()), cx.executor()).unwrap();
    let env = Arc::new(test_commit_envs());

    repo.squash_commits(vec![rev("HEAD"), rev("HEAD~2")], "x".into(), env.clone())
        .await
        .expect_err("commits that aren't next to each other can't be squashed");

    repo.squash_commits(
        vec![rev("HEAD~1"), rev("HEAD~2")],
        "second and third".into(),
        env.clone(),
    )
    .await
    .unwrap();
    assert_eq!(
        git_command_output(dir, ["rev-list", "--count", "HEAD"]).trim(),
        "3"
    );
    assert_eq!(rev("HEAD^{tree}"), head_tree);
    let subjects = git_command_output(dir, ["log", "--format=%s"]);
    assert_eq!(
        subjects.lines().collect::<Vec<_>>(),
        ["fourth", "second and third", "first"]
    );
    assert_eq!(fs::read_to_string(dir.join("a")).unwrap(), "uncommitted");

    git_command(dir, ["update-ref", "refs/remotes/origin/main", "HEAD~1"]);
    repo.squash_commits(vec![rev("HEAD"), rev("HEAD~1")], "x".into(), env.clone())
        .await
        .expect_err("pushed commits can't be squashed");
    git_command(dir, ["update-ref", "-d", "refs/remotes/origin/main"]);

    repo.squash_commits(vec![rev("HEAD~1"), rev("HEAD~2")], "root".into(), env)
        .await
        .unwrap();
    let subjects = git_command_output(dir, ["log", "--format=%s"]);
    assert_eq!(subjects.lines().collect::<Vec<_>>(), ["fourth", "root"]);
    assert_eq!(rev("HEAD^{tree}"), head_tree);
}

#[cfg(unix)]
#[gpui::test]
async fn test_commit_runs_git_hooks(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;

    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let hooks_dir = repo_dir.path().join(".git").join("hooks");
    fs::create_dir_all(&hooks_dir).unwrap();
    let write_hook = |name: &str, contents: &str| {
        let path = hooks_dir.join(name);
        fs::write(&path, contents).unwrap();
        fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    };

    write_hook("pre-commit", "#!/bin/sh\nexit 1\n");

    fs::write(repo_dir.path().join("file"), "one").unwrap();
    repo.stage_paths(vec![repo_path("file")], Arc::new(HashMap::default()))
        .await
        .unwrap();

    // Hooks must not run for untrusted repositories.
    repo.commit(
        "Commit in untrusted repo".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .expect("failing pre-commit hook should be skipped in untrusted repos");

    repo.set_trusted(true);

    fs::write(repo_dir.path().join("file"), "two").unwrap();
    repo.stage_paths(vec![repo_path("file")], Arc::new(HashMap::default()))
        .await
        .unwrap();

    repo.commit(
        "Commit blocked by hook".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .expect_err("failing pre-commit hook should abort the commit");

    write_hook("pre-commit", "#!/bin/sh\nexit 0\n");
    write_hook(
        "commit-msg",
        "#!/bin/sh\necho 'rewritten by commit-msg hook' > \"$1\"\n",
    );

    repo.commit(
        "Original message".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    let message = git_command_output(repo_dir.path(), ["log", "-1", "--pretty=%B"]);
    assert_eq!(message, "rewritten by commit-msg hook");

    write_hook("pre-commit", "#!/bin/sh\nexit 1\n");
    fs::write(repo_dir.path().join("file"), "three").unwrap();
    repo.stage_paths(vec![repo_path("file")], Arc::new(HashMap::default()))
        .await
        .unwrap();

    repo.commit(
        "Commit without verification".into(),
        None,
        CommitOptions {
            no_verify: true,
            ..Default::default()
        },
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .expect("--no-verify should skip pre-commit and commit-msg hooks");

    let message = git_command_output(repo_dir.path(), ["log", "-1", "--pretty=%B"]);
    assert_eq!(message, "Commit without verification");
}

#[gpui::test]
async fn test_load_revisions(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());

    let file1_path = repo_dir.path().join("file1");
    let file2_path = repo_dir.path().join("file2");
    let space_file_path = repo_dir.path().join("file with spaces");

    smol::fs::write(&file1_path, "file1 committed contents")
        .await
        .unwrap();
    smol::fs::write(&file2_path, "file2 committed contents")
        .await
        .unwrap();
    smol::fs::write(&space_file_path, "space file committed contents")
        .await
        .unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    // Stage files and commit
    repo.stage_paths(
        vec![
            repo_path("file1"),
            repo_path("file2"),
            repo_path("file with spaces"),
        ],
        Arc::new(HashMap::default()),
    )
    .await
    .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    // Now modify files in index but not yet committed
    smol::fs::write(&file1_path, "file1 index contents")
        .await
        .unwrap();
    repo.stage_paths(vec![repo_path("file1")], Arc::new(HashMap::default()))
        .await
        .unwrap();

    // Write working tree contents (not indexed, not committed)
    smol::fs::write(&file1_path, "file1 worktree contents")
        .await
        .unwrap();

    // Now test load_revisions
    let results = repo
        .load_revisions(
            [
                "HEAD:file1",
                ":file1",
                "HEAD:file2",
                ":file2",
                "HEAD:nonexistent",
                "HEAD:file with spaces",
                "HEAD:nonexistent file with spaces",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
        )
        .await
        .unwrap();

    assert_eq!(
        results,
        vec![
            Some(b"file1 committed contents".to_vec()),
            Some(b"file1 index contents".to_vec()),
            Some(b"file2 committed contents".to_vec()),
            Some(b"file2 committed contents".to_vec()), // untouched in index, should match HEAD
            None,
            Some(b"space file committed contents".to_vec()),
            None,
        ]
    );
}

#[gpui::test]
async fn test_blame_at_revision(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let file_name = "ürlich file1";
    fs::write(repo_dir.path().join(file_name), "line one\n").unwrap();
    git_command(repo_dir.path(), ["add", "-A"]);
    git_command(repo_dir.path(), ["commit", "-m", "First commit"]);
    let first_sha = git_command_output(repo_dir.path(), ["rev-parse", "HEAD"]);

    fs::write(repo_dir.path().join(file_name), "line one\nline two\n").unwrap();
    git_command(repo_dir.path(), ["add", "-A"]);
    git_command(repo_dir.path(), ["commit", "-m", "Second commit"]);
    let second_sha = git_command_output(repo_dir.path(), ["rev-parse", "HEAD"]);

    let blame_at_head = repo
        .blame_at_revision(repo_path(file_name), second_sha.parse().unwrap())
        .await
        .unwrap();
    assert_eq!(
        blame_at_head
            .entries
            .iter()
            .map(|entry| {
                (
                    entry.sha.to_string(),
                    entry.range.clone(),
                    entry.filename.clone(),
                    entry.previous.clone(),
                )
            })
            .collect::<Vec<_>>(),
        vec![
            (first_sha.clone(), 0..1, file_name.to_owned(), None),
            (
                second_sha.clone(),
                1..2,
                file_name.to_owned(),
                Some(format!("{first_sha} {file_name}"))
            ),
        ]
    );

    let blame_at_first = repo
        .blame_at_revision(repo_path(file_name), first_sha.parse().unwrap())
        .await
        .unwrap();
    assert_eq!(
        blame_at_first
            .entries
            .iter()
            .map(|entry| (entry.sha.to_string(), entry.range.clone()))
            .collect::<Vec<_>>(),
        vec![(first_sha.clone(), 0..1)]
    );
}

#[gpui::test]
async fn test_checkpoint_empty_repo(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    smol::fs::write(repo_dir.path().join("foo"), "foo")
        .await
        .unwrap();
    let checkpoint_sha = repo.checkpoint().await.unwrap();

    // Ensure the user can't see any branches after creating a checkpoint.
    assert_eq!(repo.branches().await.unwrap().branches.len(), 1);

    smol::fs::write(repo_dir.path().join("foo"), "bar")
        .await
        .unwrap();
    smol::fs::write(repo_dir.path().join("baz"), "qux")
        .await
        .unwrap();
    repo.restore_checkpoint(checkpoint_sha).await.unwrap();
    assert_eq!(
        smol::fs::read_to_string(repo_dir.path().join("foo"))
            .await
            .unwrap(),
        "foo"
    );
    // See TODOs above
    // assert_eq!(
    //     smol::fs::read_to_string(repo_dir.path().join("baz"))
    //         .await
    //         .ok(),
    //     None
    // );
}

#[gpui::test]
async fn test_branches_return_head_when_commit_metadata_cannot_be_read(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    smol::fs::write(repo_dir.path().join("file.txt"), "content")
        .await
        .unwrap();
    repo.stage_paths(vec![repo_path("file.txt")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    smol::fs::write(
        repo_dir.path().join(".git").join("refs/heads/broken"),
        "0a103ede22f159c792dc6405e0c8304d9bd4dc29\n",
    )
    .await
    .unwrap();

    let branches_scan = repo.branches().await.unwrap();
    assert!(branches_scan.error.is_some());
    let head_branch = branches_scan
        .branches
        .iter()
        .find(|branch| branch.is_head)
        .expect("branch list should include HEAD");
    assert!(head_branch.ref_name.starts_with("refs/heads/"));

    assert!(
        branches_scan
            .branches
            .iter()
            .all(|branch| branch.ref_name.as_ref() != "refs/heads/broken")
    );
}

#[gpui::test]
async fn test_compare_checkpoints(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());
    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    smol::fs::write(repo_dir.path().join("file1"), "content1")
        .await
        .unwrap();
    let checkpoint1 = repo.checkpoint().await.unwrap();

    smol::fs::write(repo_dir.path().join("file2"), "content2")
        .await
        .unwrap();
    let checkpoint2 = repo.checkpoint().await.unwrap();

    assert!(
        !repo
            .compare_checkpoints(checkpoint1, checkpoint2.clone())
            .await
            .unwrap()
    );

    let checkpoint3 = repo.checkpoint().await.unwrap();
    assert!(
        repo.compare_checkpoints(checkpoint2, checkpoint3)
            .await
            .unwrap()
    );
}

#[gpui::test]
async fn test_checkpoint_exclude_binary_files(cx: &mut TestAppContext) {
    disable_git_global_config();

    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    let text_path = repo_dir.path().join("main.rs");
    let bin_path = repo_dir.path().join("binary.o");

    git_init_repo(repo_dir.path());

    smol::fs::write(&text_path, "fn main() {}").await.unwrap();

    smol::fs::write(&bin_path, "some binary file here")
        .await
        .unwrap();

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    // initial commit
    repo.stage_paths(vec![repo_path("main.rs")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    let checkpoint = repo.checkpoint().await.unwrap();

    smol::fs::write(&text_path, "fn main() { println!(\"Modified\"); }")
        .await
        .unwrap();
    smol::fs::write(&bin_path, "Modified binary file")
        .await
        .unwrap();

    repo.restore_checkpoint(checkpoint).await.unwrap();

    // Text files should be restored to checkpoint state,
    // but binaries should not (they aren't tracked)
    assert_eq!(
        smol::fs::read_to_string(&text_path).await.unwrap(),
        "fn main() {}"
    );

    assert_eq!(
        smol::fs::read_to_string(&bin_path).await.unwrap(),
        "Modified binary file"
    );
}

#[test]
fn test_branches_parsing() {
    // suppress "help: octal escapes are not supported, `\0` is always null"
    #[allow(clippy::octal_escapes)]
    let input = "*\0060964da10574cd9bf06463a53bf6e0769c5c45e\0\0refs/heads/zed-patches\0refs/remotes/origin/zed-patches\0\01733187470\0John Doe\0generated protobuf\n";
    assert_eq!(
        parse_branch_input(input).unwrap(),
        vec![Branch {
            is_head: true,
            ref_name: "refs/heads/zed-patches".into(),
            upstream: Some(Upstream {
                ref_name: "refs/remotes/origin/zed-patches".into(),
                tracking: UpstreamTracking::Tracked(UpstreamTrackingStatus {
                    ahead: 0,
                    behind: 0
                })
            }),
            most_recent_commit: Some(CommitSummary {
                sha: "060964da10574cd9bf06463a53bf6e0769c5c45e".into(),
                subject: "generated protobuf".into(),
                commit_timestamp: 1733187470,
                author_name: SharedString::new_static("John Doe"),
                has_parent: false,
            })
        }]
    )
}

#[test]
fn test_branches_parsing_containing_refs_with_missing_fields() {
    #[allow(clippy::octal_escapes)]
    let input = " \090012116c03db04344ab10d50348553aa94f1ea0\0refs/heads/broken\n \0eb0cae33272689bd11030822939dd2701c52f81e\0895951d681e5561478c0acdd6905e8aacdfd2249\0refs/heads/dev\0\0\01762948725\0Wu\0Add feature\n*\0895951d681e5561478c0acdd6905e8aacdfd2249\0\0refs/heads/main\0\0\01762948695\0Wu\0Initial commit\n";

    let branches = parse_branch_input(input).unwrap();
    assert_eq!(branches.len(), 2);
    assert_eq!(
        branches,
        vec![
            Branch {
                is_head: false,
                ref_name: "refs/heads/dev".into(),
                upstream: None,
                most_recent_commit: Some(CommitSummary {
                    sha: "eb0cae33272689bd11030822939dd2701c52f81e".into(),
                    subject: "Add feature".into(),
                    commit_timestamp: 1762948725,
                    author_name: SharedString::new_static("Wu"),
                    has_parent: true,
                })
            },
            Branch {
                is_head: true,
                ref_name: "refs/heads/main".into(),
                upstream: None,
                most_recent_commit: Some(CommitSummary {
                    sha: "895951d681e5561478c0acdd6905e8aacdfd2249".into(),
                    subject: "Initial commit".into(),
                    commit_timestamp: 1762948695,
                    author_name: SharedString::new_static("Wu"),
                    has_parent: false,
                })
            }
        ]
    )
}

#[test]
fn test_upstream_branch_name() {
    let upstream = Upstream {
        ref_name: "refs/remotes/origin/feature/branch".into(),
        tracking: UpstreamTracking::Tracked(UpstreamTrackingStatus {
            ahead: 0,
            behind: 0,
        }),
    };
    assert_eq!(upstream.branch_name(), Some("feature/branch"));

    let upstream = Upstream {
        ref_name: "refs/remotes/upstream/main".into(),
        tracking: UpstreamTracking::Tracked(UpstreamTrackingStatus {
            ahead: 0,
            behind: 0,
        }),
    };
    assert_eq!(upstream.branch_name(), Some("main"));

    let upstream = Upstream {
        ref_name: "refs/heads/local".into(),
        tracking: UpstreamTracking::Tracked(UpstreamTrackingStatus {
            ahead: 0,
            behind: 0,
        }),
    };
    assert_eq!(upstream.branch_name(), None);

    // Test case where upstream branch name differs from what might be the local branch name
    let upstream = Upstream {
        ref_name: "refs/remotes/origin/feature/git-pull-request".into(),
        tracking: UpstreamTracking::Tracked(UpstreamTrackingStatus {
            ahead: 0,
            behind: 0,
        }),
    };
    assert_eq!(upstream.branch_name(), Some("feature/git-pull-request"));
}

#[test]
fn test_parse_worktrees_from_str() {
    // Empty input
    let result = parse_worktrees_from_str("", None);
    assert!(result.is_empty());

    // Single worktree (main)
    let input = "worktree /home/user/project\nHEAD abc123def\nbranch refs/heads/main\n\n";
    let result = parse_worktrees_from_str(input, Some(Path::new("/home/user/project")));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[0].sha.as_ref(), "abc123def");
    assert_eq!(result[0].ref_name, Some("refs/heads/main".into()));
    assert!(result[0].is_main);
    assert!(!result[0].is_bare);

    // Multiple worktrees
    let input = "worktree /home/user/project-wt\nHEAD def456\nbranch refs/heads/feature\n\n\
                      worktree /home/user/project\nHEAD abc123\nbranch refs/heads/main\n\n";
    let result = parse_worktrees_from_str(input, Some(Path::new("/home/user/project")));
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].path, PathBuf::from("/home/user/project-wt"));
    assert_eq!(result[0].ref_name, Some("refs/heads/feature".into()));
    assert!(!result[0].is_main);
    assert!(!result[0].is_bare);
    assert_eq!(result[1].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[1].ref_name, Some("refs/heads/main".into()));
    assert!(result[1].is_main);
    assert!(!result[1].is_bare);

    // Detached HEAD entry (included with ref_name: None)
    let input = "worktree /home/user/project\nHEAD abc123\nbranch refs/heads/main\n\n\
                      worktree /home/user/detached\nHEAD def456\ndetached\n\n";
    let result = parse_worktrees_from_str(input, Some(Path::new("/home/user/project")));
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[0].ref_name, Some("refs/heads/main".into()));
    assert!(result[0].is_main);
    assert_eq!(result[1].path, PathBuf::from("/home/user/detached"));
    assert_eq!(result[1].ref_name, None);
    assert_eq!(result[1].sha.as_ref(), "def456");
    assert!(!result[1].is_main);
    assert!(!result[1].is_bare);

    // Bare repo entry with no main worktree.
    let input = "worktree /home/user/bare.git\nHEAD abc123\nbare\n\n\
                      worktree /home/user/project\nHEAD def456\nbranch refs/heads/main\n\n";
    let result = parse_worktrees_from_str(input, None);
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].path, PathBuf::from("/home/user/bare.git"));
    assert_eq!(result[0].ref_name, None);
    assert!(!result[0].is_main);
    assert!(result[0].is_bare);
    assert_eq!(result[1].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[1].ref_name, Some("refs/heads/main".into()));
    assert!(!result[1].is_main);
    assert!(!result[1].is_bare);

    // Extra porcelain lines (locked, prunable) should be ignored
    let input = "worktree /home/user/project\nHEAD abc123\nbranch refs/heads/main\n\n\
                      worktree /home/user/locked-wt\nHEAD def456\nbranch refs/heads/locked-branch\nlocked\n\n\
                      worktree /home/user/prunable-wt\nHEAD 789aaa\nbranch refs/heads/prunable-branch\nprunable\n\n";
    let result = parse_worktrees_from_str(input, Some(Path::new("/home/user/project")));
    assert_eq!(result.len(), 3);
    assert_eq!(result[0].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[0].ref_name, Some("refs/heads/main".into()));
    assert!(result[0].is_main);
    assert_eq!(result[1].path, PathBuf::from("/home/user/locked-wt"));
    assert_eq!(result[1].ref_name, Some("refs/heads/locked-branch".into()));
    assert!(!result[1].is_main);
    assert_eq!(result[2].path, PathBuf::from("/home/user/prunable-wt"));
    assert_eq!(
        result[2].ref_name,
        Some("refs/heads/prunable-branch".into())
    );
    assert!(!result[2].is_main);

    // Leading/trailing whitespace on lines should be tolerated
    let input = "  worktree /home/user/project  \n  HEAD abc123  \n  branch refs/heads/main  \n\n";
    let result = parse_worktrees_from_str(input, Some(Path::new("/home/user/project")));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[0].sha.as_ref(), "abc123");
    assert_eq!(result[0].ref_name, Some("refs/heads/main".into()));
    assert!(result[0].is_main);

    // Windows-style line endings should be handled
    let input = "worktree /home/user/project\r\nHEAD abc123\r\nbranch refs/heads/main\r\n\r\n";
    let result = parse_worktrees_from_str(input, Some(Path::new("/home/user/project")));
    assert_eq!(result.len(), 1);
    assert_eq!(result[0].path, PathBuf::from("/home/user/project"));
    assert_eq!(result[0].sha.as_ref(), "abc123");
    assert_eq!(result[0].ref_name, Some("refs/heads/main".into()));
    assert!(result[0].is_main);
}

#[gpui::test]
async fn test_create_and_list_worktrees(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo");
    let worktrees_dir = temp_dir.path().join("worktrees");

    fs::create_dir_all(&repo_dir).unwrap();
    fs::create_dir_all(&worktrees_dir).unwrap();

    git_init_repo(&repo_dir);

    let repo = RealGitRepository::new(
        &repo_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    // Create an initial commit (required for worktrees)
    smol::fs::write(repo_dir.join("file.txt"), "content")
        .await
        .unwrap();
    repo.stage_paths(vec![repo_path("file.txt")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    // List worktrees — should have just the main one
    let worktrees = repo.worktrees().await.unwrap();
    assert_eq!(worktrees.len(), 1);
    assert_eq!(
        worktrees[0].path.canonicalize().unwrap(),
        repo_dir.canonicalize().unwrap()
    );

    let worktree_path = worktrees_dir.join("some-worktree");

    // Create a new worktree
    repo.create_worktree(
        CreateWorktreeTarget::NewBranch {
            branch_name: "test-branch".to_string(),
            base_sha: Some("HEAD".to_string()),
        },
        worktree_path.clone(),
    )
    .await
    .unwrap();

    // List worktrees — should have two
    let worktrees = repo.worktrees().await.unwrap();
    assert_eq!(worktrees.len(), 2);

    let new_worktree = worktrees
        .iter()
        .find(|w| w.display_name() == "test-branch")
        .expect("should find worktree with test-branch");
    assert_eq!(
        new_worktree.path.canonicalize().unwrap(),
        worktree_path.canonicalize().unwrap(),
    );

    // The new worktree's git metadata directory should report a creation
    // time, resolved via the worktree's `.git` file.
    let created_at = repo
        .worktree_created_at(worktree_path.clone())
        .await
        .unwrap();
    assert!(
        created_at.is_some(),
        "creation time should be available for a freshly created worktree"
    );

    // A path with no worktree at all reports `None`.
    let missing = repo
        .worktree_created_at(worktrees_dir.join("does-not-exist"))
        .await
        .unwrap();
    assert_eq!(missing, None);
}

#[gpui::test]
async fn test_remove_worktree(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo");
    let worktrees_dir = temp_dir.path().join("worktrees");
    git_init_repo(&repo_dir);

    let repo = RealGitRepository::new(
        &repo_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    // Create an initial commit
    smol::fs::write(repo_dir.join("file.txt"), "content")
        .await
        .unwrap();
    repo.stage_paths(vec![repo_path("file.txt")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    // Create a worktree
    let worktree_path = worktrees_dir.join("worktree-to-remove");
    repo.create_worktree(
        CreateWorktreeTarget::NewBranch {
            branch_name: "to-remove".to_string(),
            base_sha: Some("HEAD".to_string()),
        },
        worktree_path.clone(),
    )
    .await
    .unwrap();

    // Remove the worktree
    repo.remove_worktree(worktree_path.clone(), false)
        .await
        .unwrap();

    // Verify the directory is removed
    let worktrees = repo.worktrees().await.unwrap();
    assert_eq!(worktrees.len(), 1);
    assert!(
        worktrees.iter().all(|w| w.display_name() != "to-remove"),
        "removed worktree should not appear in list"
    );
    assert!(!worktree_path.exists());

    // Create a worktree
    let worktree_path = worktrees_dir.join("dirty-wt");
    repo.create_worktree(
        CreateWorktreeTarget::NewBranch {
            branch_name: "dirty-wt".to_string(),
            base_sha: Some("HEAD".to_string()),
        },
        worktree_path.clone(),
    )
    .await
    .unwrap();

    assert!(worktree_path.exists());

    // Add uncommitted changes in the worktree
    smol::fs::write(worktree_path.join("dirty-file.txt"), "uncommitted")
        .await
        .unwrap();

    // Non-force removal should fail with dirty worktree
    let result = repo.remove_worktree(worktree_path.clone(), false).await;
    assert!(
        result.is_err(),
        "non-force removal of dirty worktree should fail"
    );

    // Force removal should succeed
    repo.remove_worktree(worktree_path.clone(), true)
        .await
        .unwrap();

    let worktrees = repo.worktrees().await.unwrap();
    assert_eq!(worktrees.len(), 1);
    assert!(!worktree_path.exists());
}

#[gpui::test]
async fn test_rename_worktree(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo");
    let worktrees_dir = temp_dir.path().join("worktrees");

    git_init_repo(&repo_dir);

    let repo = RealGitRepository::new(
        &repo_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    // Create an initial commit
    smol::fs::write(repo_dir.join("file.txt"), "content")
        .await
        .unwrap();
    repo.stage_paths(vec![repo_path("file.txt")], Arc::new(HashMap::default()))
        .await
        .unwrap();
    repo.commit(
        "Initial commit".into(),
        None,
        CommitOptions::default(),
        AskPassDelegate::new(&mut cx.to_async(), |_, _, _| {}),
        Arc::new(test_commit_envs()),
    )
    .await
    .unwrap();

    // Create a worktree
    let old_path = worktrees_dir.join("old-worktree-name");
    repo.create_worktree(
        CreateWorktreeTarget::NewBranch {
            branch_name: "old-name".to_string(),
            base_sha: Some("HEAD".to_string()),
        },
        old_path.clone(),
    )
    .await
    .unwrap();

    assert!(old_path.exists());

    // Move the worktree to a new path
    let new_path = worktrees_dir.join("new-worktree-name");
    repo.rename_worktree(old_path.clone(), new_path.clone())
        .await
        .unwrap();

    // Verify the old path is gone and new path exists
    assert!(!old_path.exists());
    assert!(new_path.exists());

    // Verify it shows up in worktree list at the new path
    let worktrees = repo.worktrees().await.unwrap();
    assert_eq!(worktrees.len(), 2);
    let moved_worktree = worktrees
        .iter()
        .find(|w| w.display_name() == "old-name")
        .expect("should find worktree by branch name");
    assert_eq!(
        moved_worktree.path.canonicalize().unwrap(),
        new_path.canonicalize().unwrap()
    );
}

#[gpui::test]
async fn test_initial_graph_data_ref_set(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();
    let git = repo.git_binary();

    let graph_commits = async || {
        let (tx, rx) = smol::channel::unbounded();
        repo.initial_graph_data(LogSource::All, LogOrder::DateOrder, tx)
            .await
            .unwrap();
        let mut commits = std::collections::HashSet::new();
        while let Ok(chunk) = rx.try_recv() {
            for commit in chunk {
                commits.insert(commit.sha);
            }
        }
        commits
    };

    smol::fs::write(repo_dir.path().join("file1"), "1")
        .await
        .unwrap();
    let branch_sha = repo.checkpoint().await.unwrap().commit_sha;
    repo.update_ref("refs/heads/main".into(), branch_sha.to_string())
        .await
        .unwrap();

    smol::fs::write(repo_dir.path().join("file2"), "2")
        .await
        .unwrap();
    let hidden_sha = repo.checkpoint().await.unwrap().commit_sha;
    repo.update_ref("refs/custom/hidden".into(), hidden_sha.to_string())
        .await
        .unwrap();

    let graph = graph_commits().await;
    assert!(graph.contains(&branch_sha));
    assert!(!graph.contains(&hidden_sha));

    git.build_command(&["update-ref", "--no-deref", "HEAD", &hidden_sha.to_string()])
        .output()
        .await
        .unwrap();

    let graph = graph_commits().await;
    assert!(graph.contains(&branch_sha));
    assert!(graph.contains(&hidden_sha));
}

#[gpui::test]
async fn test_check_for_pushed_commit(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo");
    git_init_repo(&repo_dir);

    let repo = RealGitRepository::new(
        &repo_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    // New repo doesn't have any commits yet
    assert!(repo.check_for_pushed_commit().await.unwrap().is_empty());

    git_command(
        &repo_dir,
        ["commit", "--allow-empty", "-m", "Initial commit"],
    );

    // No remote branches exist yet
    assert!(repo.check_for_pushed_commit().await.unwrap().is_empty());

    // Create simulated remote branches
    git_command(
        &repo_dir,
        ["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    git_command(
        &repo_dir,
        ["update-ref", "refs/remotes/origin/other-branch", "HEAD"],
    );
    assert_eq!(
        repo.check_for_pushed_commit().await.unwrap(),
        vec![
            SharedString::from("origin/main"),
            SharedString::from("origin/other-branch")
        ]
    );

    // Switch to a new branch, commit but do not push
    git_command(&repo_dir, ["switch", "-c", "local-feature"]);
    git_command(&repo_dir, ["commit", "--allow-empty", "-m", "Local commit"]);

    // New commit has not been pushed
    assert!(repo.check_for_pushed_commit().await.unwrap().is_empty());
}

#[test]
fn test_original_repo_path_from_common_dir() {
    // Normal repo: common_dir is <work_dir>/.git
    assert_eq!(
        original_repo_path_from_common_dir(Path::new("/code/zed5/.git")),
        Some(PathBuf::from("/code/zed5"))
    );

    // Worktree: common_dir is the main repo's .git
    // (same result — that's the point, it always traces back to the original)
    assert_eq!(
        original_repo_path_from_common_dir(Path::new("/code/zed5/.git")),
        Some(PathBuf::from("/code/zed5"))
    );

    // Bare repo: no .git suffix, returns None (no working-tree root)
    assert_eq!(
        original_repo_path_from_common_dir(Path::new("/code/zed5.git")),
        None
    );

    // Root-level .git directory
    assert_eq!(
        original_repo_path_from_common_dir(Path::new("/.git")),
        Some(PathBuf::from("/"))
    );
}

#[gpui::test]
async fn test_default_branch(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let repo_dir = tempfile::tempdir().unwrap();
    git_init_repo(repo_dir.path());

    let repo = RealGitRepository::new(
        &repo_dir.path().join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    assert_eq!(repo.default_branch(false).await.unwrap(), None);

    git_command(
        repo_dir.path(),
        ["commit", "--allow-empty", "-m", "Initial commit"],
    );

    assert_eq!(
        repo.default_branch(false).await.unwrap(),
        Some("main".into())
    );

    git_command(
        repo_dir.path(),
        ["update-ref", "refs/remotes/origin/main", "HEAD"],
    );
    git_command(
        repo_dir.path(),
        [
            "symbolic-ref",
            "refs/remotes/origin/HEAD",
            "refs/remotes/origin/main",
        ],
    );

    assert_eq!(
        repo.default_branch(false).await.unwrap(),
        Some("main".into())
    );
    assert_eq!(
        repo.default_branch(true).await.unwrap(),
        Some("origin/main".into())
    );
}

impl RealGitRepository {
    /// Force a Git garbage collection on the repository.
    fn gc(&self) -> BoxFuture<'_, Result<()>> {
        let working_directory = self.command_directory();
        let git_directory = self.path();
        let git_binary_path = self.any_git_binary_path.clone();
        let executor = self.executor.clone();
        self.executor
            .spawn(async move {
                let git_binary_path = git_binary_path.clone();
                let git = GitBinary::new(
                    git_binary_path,
                    working_directory,
                    git_directory,
                    executor,
                    true,
                );
                git.run(&["gc", "--prune"]).await?;
                Ok(())
            })
            .boxed()
    }
}

#[test]
fn test_parse_remote_urls() {
    let stdout = concat!(
        "origin\thttps://github.com/zed-industries/zed.git (fetch) [blob:none]\n",
        "origin\thttps://github.com/zed-industries/zed.git (push)\n",
        "upstream\t/Users/user/My Projects/upstream.git (fetch)\n",
        "upstream\t/Users/user/My Projects/upstream.git (push)\n",
        "a\t/x (fetch) dir (fetch)\n",
        "a\t/x (fetch) dir (push)\n",
        "archive\t/tmp/remote [archive].git (fetch)\n",
        "archive\t/tmp/remote [archive].git (push)\n",
    );

    let remote_urls = parse_remote_urls(stdout);
    assert_eq!(remote_urls.len(), 4);
    assert_eq!(
        remote_urls.get("origin").map(String::as_str),
        Some("https://github.com/zed-industries/zed.git")
    );
    assert_eq!(
        remote_urls.get("upstream").map(String::as_str),
        Some("/Users/user/My Projects/upstream.git")
    );
    assert_eq!(
        remote_urls.get("a").map(String::as_str),
        Some("/x (fetch) dir")
    );
    assert_eq!(
        remote_urls.get("archive").map(String::as_str),
        Some("/tmp/remote [archive].git")
    );
}

#[gpui::test]
async fn test_remote_urls(cx: &mut TestAppContext) {
    disable_git_global_config();
    cx.executor().allow_parking();

    let temp_dir = tempfile::tempdir().unwrap();
    let repo_dir = temp_dir.path().join("repo");
    std::fs::create_dir_all(&repo_dir).unwrap();

    git_init_repo(&repo_dir);

    let repo = RealGitRepository::new(
        &repo_dir.join(".git"),
        None,
        Some("git".into()),
        cx.executor(),
    )
    .unwrap();

    let git = repo.git_binary();
    git.run(&[
        "remote",
        "add",
        "origin",
        "https://github.com/zed-industries/zed.git",
    ])
    .await
    .unwrap();
    git.run(&[
        "remote",
        "add",
        "upstream",
        "/Users/user/My Projects/upstream.git",
    ])
    .await
    .unwrap();
    git.run(&["config", "remote.origin.promisor", "true"])
        .await
        .unwrap();
    git.run(&["config", "remote.origin.partialclonefilter", "blob:none"])
        .await
        .unwrap();

    let remote_urls = repo.remote_urls().await;
    assert_eq!(remote_urls.len(), 2);
    assert_eq!(
        remote_urls.get("origin").unwrap(),
        "https://github.com/zed-industries/zed.git"
    );
    assert_eq!(
        remote_urls.get("upstream").unwrap(),
        "/Users/user/My Projects/upstream.git"
    );
}
