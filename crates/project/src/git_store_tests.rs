use super::*;
use crate::Project;
use fs::{FakeBlobReadGate, FakeFs, Fs};
use git::repository::{RepoPath, repo_path};
use gpui::proptest::prelude::*;
use gpui::{TestAppContext, UpdateGlobal};
use rand::{SeedableRng, rngs::StdRng};
use serde_json::json;
use settings::SettingsStore;
use std::path::{Path, PathBuf};

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
    });
}

type TestPasswordPrompt = (
    String,
    oneshot::Sender<EncryptedPassword>,
    oneshot::Receiver<()>,
);

fn test_askpass_delegate(
    cx: &mut TestAppContext,
) -> (AskPassDelegate, mpsc::UnboundedReceiver<TestPasswordPrompt>) {
    let (prompt_sender, prompt_receiver) = mpsc::unbounded();
    let delegate = AskPassDelegate::new_with_cancellation(
        &mut cx.to_async(),
        move |prompt, response_sender, cancellation, _| {
            prompt_sender
                .unbounded_send((prompt, response_sender, cancellation))
                .expect("prompt receiver should remain open");
        },
    );
    (delegate, prompt_receiver)
}

#[gpui::test]
async fn ending_remote_operation_cancels_active_askpass(cx: &mut TestAppContext) {
    let delegates = RemoteAskPassDelegates::default();
    let (delegate, mut prompts) = test_askpass_delegate(cx);
    let operation = RemoteAskPassOperation::new(1, delegate, delegates.clone());
    let password_request = cx.executor().spawn({
        let delegates = delegates.clone();
        async move { request_remote_password(&delegates, 1, "Password:".to_string()).await }
    });
    let (_, response_sender, cancellation) = prompts
        .next()
        .await
        .expect("password prompt should be received");

    drop(operation);

    assert!(cancellation.await.is_err());
    let Err(error) = password_request.await else {
        panic!("password request should be cancelled")
    };
    assert!(error.to_string().contains("remote Git operation ended"));
    assert!(delegates.lock().is_empty());
    drop(response_sender);
}

#[gpui::test]
async fn successful_remote_askpass_allows_another_prompt(cx: &mut TestAppContext) {
    let delegates = RemoteAskPassDelegates::default();
    let (delegate, mut prompts) = test_askpass_delegate(cx);
    let operation = RemoteAskPassOperation::new(1, delegate, delegates.clone());

    for expected_prompt in ["Username:", "Password:"] {
        let password_request = cx.executor().spawn({
            let delegates = delegates.clone();
            async move { request_remote_password(&delegates, 1, expected_prompt.to_string()).await }
        });
        let (prompt, response_sender, cancellation) = prompts
            .next()
            .await
            .expect("password prompt should be received");
        assert_eq!(prompt, expected_prompt);
        assert!(
            response_sender
                .send(
                    EncryptedPassword::try_from("secret")
                        .expect("test password should be encryptable")
                )
                .is_ok()
        );
        assert!(password_request.await.is_ok());
        assert!(cancellation.await.is_err());
        assert!(
            delegates
                .lock()
                .get(&1)
                .expect("operation should remain registered")
                .active_request_cancellation
                .is_none()
        );
    }

    drop(operation);
}

#[gpui::test]
async fn concurrent_remote_askpass_request_is_rejected(cx: &mut TestAppContext) {
    let delegates = RemoteAskPassDelegates::default();
    let (delegate, mut prompts) = test_askpass_delegate(cx);
    let operation = RemoteAskPassOperation::new(1, delegate, delegates.clone());
    let first_request = cx.executor().spawn({
        let delegates = delegates.clone();
        async move { request_remote_password(&delegates, 1, "First:".to_string()).await }
    });
    let (_, response_sender, cancellation) = prompts
        .next()
        .await
        .expect("first password prompt should be received");

    let Err(error) = request_remote_password(&delegates, 1, "Second:".to_string()).await else {
        panic!("concurrent prompt should be rejected");
    };

    assert!(error.to_string().contains("already active"));
    assert!(prompts.next().now_or_never().is_none());

    drop(operation);
    assert!(cancellation.await.is_err());
    assert!(first_request.await.is_err());
    drop(response_sender);
}

#[gpui::test]
async fn remote_askpass_is_rejected_after_operation_ends(cx: &mut TestAppContext) {
    let delegates = RemoteAskPassDelegates::default();
    let (delegate, mut prompts) = test_askpass_delegate(cx);
    let operation = RemoteAskPassOperation::new(1, delegate, delegates.clone());
    drop(operation);

    let Err(error) = request_remote_password(&delegates, 1, "Password:".to_string()).await else {
        panic!("prompt should be rejected after operation ends");
    };

    assert!(error.to_string().contains("no longer exists"));
    assert!(prompts.next().now_or_never().is_none());
}

#[gpui::test]
async fn late_remote_askpass_response_does_not_restore_operation(cx: &mut TestAppContext) {
    let delegates = RemoteAskPassDelegates::default();
    let (delegate, mut prompts) = test_askpass_delegate(cx);
    let operation = RemoteAskPassOperation::new(1, delegate, delegates.clone());
    let password_request = cx.executor().spawn({
        let delegates = delegates.clone();
        async move { request_remote_password(&delegates, 1, "Password:".to_string()).await }
    });
    let (_, response_sender, cancellation) = prompts
        .next()
        .await
        .expect("password prompt should be received");

    drop(operation);
    assert!(cancellation.await.is_err());
    assert!(
        response_sender
            .send(
                EncryptedPassword::try_from("secret").expect("test password should be encryptable")
            )
            .is_err()
    );
    assert!(password_request.await.is_err());
    assert!(delegates.lock().is_empty());
}

#[test]
fn test_is_submodule_git_dir() {
    assert!(is_submodule_git_dir(Path::new("/Foo/.git/modules/Bar")));
    assert!(is_submodule_git_dir(Path::new(
        "/Foo/.git/modules/nested/modules/Baz"
    )));
    // Bare superprojects keep their git dir in a `*.git` directory.
    assert!(is_submodule_git_dir(Path::new("/Foo/foo.git/modules/Bar")));

    // Not submodules: a normal repo, a linked worktree, and a bare repo.
    assert!(!is_submodule_git_dir(Path::new("/Foo/Bar/.git")));
    assert!(!is_submodule_git_dir(Path::new(
        "/repo/.git/worktrees/feature"
    )));
    assert!(!is_submodule_git_dir(Path::new("/foo/.bare")));
    // A directory literally named `modules` that isn't under a git dir.
    assert!(!is_submodule_git_dir(Path::new("/Foo/modules/Bar")));
}

#[gpui::test]
async fn test_get_permalink_for_file_without_selection(cx: &mut TestAppContext) {
    use util::rel_path::rel_path;

    init_test(cx);
    cx.update(|cx| {
        GitHostingProviderRegistry::default_global(cx);
        git_hosting_providers::init(cx);
    });

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        Path::new("/project"),
        json!({
            ".git": {},
            "src": { "main.rs": "fn main() {}\n" },
        }),
    )
    .await;

    let sha = "e6ebe7974deb6bb6cc0e2595c8ec31f0c71084b7";
    fs.set_head_for_repo(
        Path::new("/project/.git"),
        &[("src/main.rs", "fn main() {}\n".into())],
        sha,
    );
    fs.set_remote_for_repo(
        Path::new("/project/.git"),
        "origin",
        "https://github.com/zed-industries/zed.git",
    );

    let project = Project::test(fs.clone(), [Path::new("/project")], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;

    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let project_path = ProjectPath {
        worktree_id,
        path: rel_path("src/main.rs").into(),
    };

    let permalink = project
        .update(cx, |project, cx| {
            project.get_file_permalink(&project_path, cx)
        })
        .await
        .unwrap();

    assert_eq!(
        permalink.as_str(),
        &format!("https://github.com/zed-industries/zed/blob/{sha}/src/main.rs")
    );
    assert!(permalink.fragment().is_none());
}

#[gpui::test]
async fn test_resolve_git_worktree_to_main_repo_ignores_submodule(cx: &mut TestAppContext) {
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        Path::new("/Foo"),
        json!({
            ".git": {
                "modules": {
                    "Bar": {
                        "HEAD": "ref: refs/heads/main"
                    }
                }
            },
            "Bar": {
                ".git": "gitdir: ../.git/modules/Bar\n",
                "src": { "main.rs": "" }
            }
        }),
    )
    .await;

    // A submodule must not resolve to the superproject's `.git/modules/<name>`;
    // it stays at its own working directory (handled by the caller falling back
    // to the raw path).
    let resolved = resolve_git_worktree_to_main_repo(fs.as_ref(), Path::new("/Foo/Bar")).await;
    assert_eq!(resolved, None);
}

#[gpui::test]
fn test_decode_git_text_windows_1251_one_line_change(cx: &mut TestAppContext) {
    let old_text = "строка один\nстрока два\n";
    let new_text = "строка один\nстрока три\n";
    let (old_bytes, _, _) = encoding_rs::WINDOWS_1251.encode(old_text);
    let (new_bytes, _, _) = encoding_rs::WINDOWS_1251.encode(new_text);

    let decoded_old = decode_git_text(old_bytes.into_owned()).unwrap();
    let decoded_new = decode_git_text(new_bytes.into_owned()).unwrap();
    let buffer = cx.new(|cx| Buffer::local(decoded_new, cx));
    let buffer_snapshot = buffer.read_with(cx, |buffer, _| buffer.snapshot());
    let diff = cx.new(|cx| BufferDiff::new_with_base_text(&decoded_old, &buffer_snapshot, cx));
    let diff = diff.update(cx, |diff, cx| diff.snapshot(cx));
    let hunks = diff.hunks(&buffer_snapshot).collect::<Vec<_>>();
    let [hunk] = hunks.as_slice() else {
        panic!("expected one modified hunk, got {hunks:?}");
    };

    assert_eq!(hunk.range, text::Point::new(1, 0)..text::Point::new(2, 0));
    assert_eq!(
        hunk.diff_base_byte_range,
        old_text.find("строка два").unwrap()..old_text.len()
    );
}

#[gpui::test]
async fn test_open_uncommitted_diff_skips_symlinks(cx: &mut TestAppContext) {
    use util::rel_path::rel_path;

    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        Path::new("/project"),
        json!({
            ".git": {},
            "target.txt": "rule one\nrule two\n",
        }),
    )
    .await;
    fs.insert_symlink("/project/agents.md", PathBuf::from("target.txt"))
        .await;

    fs.set_head_and_index_for_repo(
        Path::new("/project/.git"),
        &[
            // git stores the symlink's target path as the blob for `agents.md`
            ("agents.md", "target.txt".into()),
            ("target.txt", "rule one\n".into()),
        ],
    );

    let project = Project::test(fs.clone(), [Path::new("/project")], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;

    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });

    // symlink file should not produce a base diff
    let symlink_buffer = project
        .update(cx, |project, cx| {
            project.open_buffer((worktree_id, rel_path("agents.md")), cx)
        })
        .await
        .unwrap();
    let symlink_diff = project
        .update(cx, |project, cx| {
            project.open_uncommitted_diff(symlink_buffer, cx)
        })
        .await
        .unwrap();
    symlink_diff.read_with(cx, |diff, _| {
        assert!(
            !diff.base_text_exists(),
            "symlinked buffer should not have a git diff base"
        );
    });

    // regular file should still produce a base diff
    let regular_buffer = project
        .update(cx, |project, cx| {
            project.open_buffer((worktree_id, rel_path("target.txt")), cx)
        })
        .await
        .unwrap();
    let regular_diff = project
        .update(cx, |project, cx| {
            project.open_uncommitted_diff(regular_buffer, cx)
        })
        .await
        .unwrap();
    regular_diff.read_with(cx, |diff, _| {
        assert!(
            diff.base_text_exists(),
            "regular file should have a git diff base"
        );
    });
}

#[gpui::test]
async fn test_merge_base_status_uses_worktree_contents(cx: &mut TestAppContext) {
    use util::rel_path::rel_path;

    init_test(cx);

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        Path::new("/project"),
        json!({
            ".git": {},
            "committed.txt": "base\n",
        }),
    )
    .await;
    fs.set_head_and_index_for_repo(
        Path::new("/project/.git"),
        &[("committed.txt", "head\n".into())],
    );
    fs.set_merge_base_content_for_repo(
        Path::new("/project/.git"),
        &[("committed.txt", "base\n".into())],
    );

    let project = Project::test(fs.clone(), [Path::new("/project")], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;

    let worktree_id = project.read_with(cx, |project, cx| {
        project.worktrees(cx).next().unwrap().read(cx).id()
    });
    let git_store = project.read_with(cx, |project, _| project.git_store().clone());
    let project_path = (worktree_id, rel_path("committed.txt")).into();
    let buffer = project
        .update(cx, |project, cx| {
            project.open_buffer((worktree_id, rel_path("committed.txt")), cx)
        })
        .await
        .unwrap();
    let buffer_id = buffer.read_with(cx, |buffer, _| buffer.remote_id());

    git_store.read_with(cx, |git_store, cx| {
        assert!(
            git_store
                .project_path_git_status(&project_path, cx)
                .is_some_and(|status| status.has_changes())
        );
    });
    cx.update(|cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.git.get_or_insert_default().diff_base =
                    Some(settings::GitDiffBaseSetting::DefaultBranch);
            });
        });
    });
    cx.run_until_parked();

    let display_diff = git_store
        .update(cx, |git_store, cx| {
            git_store.open_display_diff(buffer.clone(), cx)
        })
        .await
        .unwrap();
    display_diff.read_with(cx, |diff, cx| {
        assert_eq!(diff.base_text_string(cx).as_deref(), Some("base\n"));
    });
    git_store.read_with(cx, |git_store, cx| {
        assert_eq!(git_store.display_status_for_buffer_id(buffer_id, cx), None);
        assert_eq!(
            git_store.display_status_for_project_path(&project_path, cx),
            None
        );

        let raw_snapshot = git_store.repo_snapshots(cx).into_values().next().unwrap();
        let display_snapshot = git_store
            .display_repo_snapshots(cx)
            .into_values()
            .next()
            .unwrap();
        assert_eq!(
            raw_snapshot
                .statuses_by_path
                .iter()
                .map(|entry| entry.repo_path.clone())
                .collect::<Vec<_>>(),
            vec![repo_path("committed.txt")]
        );
        assert_eq!(display_snapshot.statuses_by_path.iter().count(), 0);
    });

    fs.set_merge_base_content_for_repo(
        Path::new("/project/.git"),
        &[("committed.txt", "head\n".into())],
    );
    let repository = project.read_with(cx, |project, cx| project.active_repository(cx).unwrap());
    let branches = repository.read_with(cx, |repository, _| {
        repository.snapshot().branch_list.to_vec()
    });
    repository.update(cx, |repository, cx| {
        repository.set_branch_list_for_test(branches, cx)
    });
    cx.run_until_parked();

    git_store.read_with(cx, |git_store, cx| {
        assert!(
            git_store
                .display_status_for_buffer_id(buffer_id, cx)
                .is_some_and(|status| status.has_changes())
        );
    });

    let repository_id = repository.read_with(cx, |repository, _| repository.id);
    let display_diff_list = git_store
        .read_with(cx, |git_store, _| {
            git_store.display_diff_for_repo(repository_id)
        })
        .unwrap();
    let weak_display_diff_list = display_diff_list.downgrade();
    drop(display_diff_list);
    drop(display_diff);
    cx.update(|cx| {
        SettingsStore::update_global(cx, |settings, cx| {
            settings.update_user_settings(cx, |settings| {
                settings.git.get_or_insert_default().diff_base =
                    Some(settings::GitDiffBaseSetting::Head);
            });
        });
    });
    cx.run_until_parked();

    git_store.read_with(cx, |git_store, _| {
        assert!(git_store.display_diff_for_repo(repository_id).is_none());
    });
    assert!(weak_display_diff_list.upgrade().is_none());
}

async fn setup_gated_blob_reads(
    cx: &mut TestAppContext,
    count: usize,
) -> (FakeBlobReadGate, Entity<Repository>, Vec<git::Oid>) {
    use util::path;

    let project_root = Path::new(path!("/project"));
    let dot_git = project_root.join(".git");
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(project_root, json!({ ".git": {} })).await;

    let entries = (0..count)
        .map(|index| (format!("f{index:02}.txt"), format!("blob-{index:02}\n")))
        .collect::<Vec<_>>();
    let entry_refs = entries
        .iter()
        .map(|(name, content)| (name.as_str(), content.clone()))
        .collect::<Vec<_>>();
    let oids = fs.set_merge_base_content_for_repo(&dot_git, &entry_refs);
    let gate = fs.install_blob_read_gate_for_repo(&dot_git);

    let project = Project::test(fs, [project_root], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;
    let repository = project.read_with(cx, |project, cx| project.active_repository(cx).unwrap());
    (gate, repository, oids)
}

#[gpui::test]
async fn test_open_diff_since_after_buffer_edit(cx: &mut TestAppContext) {
    init_test(cx);
    for (has_base, fail_index_write) in [(true, false), (false, false), (true, true), (false, true)]
    {
        let fs = FakeFs::new(cx.executor());
        fs.insert_tree(
            util::path!("/project"),
            json!({ ".git": {}, "file.txt": "old\n" }),
        )
        .await;
        let oids = fs.set_merge_base_content_for_repo(
            util::path!("/project/.git").as_ref(),
            &[("file.txt", "old\n".to_owned())],
        );
        let oid = *oids.first().expect("base blob");
        let gate = fs.install_blob_read_gate_for_repo(util::path!("/project/.git").as_ref());
        let project = Project::test(fs.clone(), [util::path!("/project").as_ref()], cx).await;
        project
            .update(cx, |project, cx| project.git_scans_complete(cx))
            .await;
        let repository = project.read_with(cx, |project, cx| {
            project.active_repository(cx).expect("repository")
        });
        let buffer = project
            .update(cx, |project, cx| {
                project.open_local_buffer(util::path!("/project/file.txt"), cx)
            })
            .await
            .expect("open buffer");
        let git_store = project.read_with(cx, |project, _| project.git_store().clone());
        let _staged_diff = if fail_index_write {
            fs.with_git_state(util::path!("/project/.git").as_ref(), false, |state| {
                state.simulated_index_write_error_message = Some("index write failed".to_owned());
            })
            .expect("configure index write failure");
            Some(
                git_store
                    .update(cx, |git_store, cx| {
                        git_store.open_staged_diff(buffer.clone(), cx)
                    })
                    .await
                    .expect("open staged diff"),
            )
        } else {
            None
        };
        let (index_error_sender, index_error_receiver) = std::sync::mpsc::channel();
        let _subscription = cx.update(|cx| {
            cx.subscribe(&git_store, move |_, event, _| {
                if let GitStoreEvent::IndexWriteError(error) = event {
                    index_error_sender
                        .send(error.to_string())
                        .expect("record index error");
                }
            })
        });
        let (release_sender, release_receiver) = oneshot::channel::<()>();
        let held_job = repository.update(cx, |repository, _| {
            repository.send_job("hold", None, move |_, _| async move {
                release_receiver.await.expect("release job queue");
            })
        });
        let mut diff_task = git_store.update(cx, |git_store, cx| {
            git_store.open_diff_since(has_base.then_some(oid), buffer.clone(), repository, cx)
        });
        cx.run_until_parked();
        assert_eq!(gate.waiting(), usize::from(has_base));
        buffer.update(cx, |buffer, cx| {
            buffer.set_text("new\nextra\n", cx);
        });
        cx.run_until_parked();
        gate.open();
        cx.run_until_parked();
        assert!((&mut diff_task).now_or_never().is_none());
        buffer.update(cx, |buffer, cx| {
            buffer.set_text("latest\nextra\nthird\n", cx);
        });
        cx.run_until_parked();
        if fail_index_write {
            git_store.update(cx, |git_store, cx| {
                git_store.write_index_text_for_buffer_id(
                    buffer.read(cx).remote_id(),
                    Some("latest\nextra\nthird\n".to_owned()),
                    cx,
                );
            });
        }
        release_sender.send(()).expect("release job queue");
        held_job.await.expect("held job");
        let diff = diff_task.await.expect("open diff");
        diff.read_with(cx, |diff, cx| {
            assert_eq!(diff.changed_row_counts(), (3, u32::from(has_base)));
            assert_eq!(
                diff.snapshot(cx).buffer_version(),
                &buffer.read(cx).version()
            );
        });
        cx.run_until_parked();
        if fail_index_write {
            assert_eq!(
                index_error_receiver.try_recv().expect("index write failed"),
                "index write failed",
            );
        }
    }
}

#[gpui::test]
async fn test_blob_reads_are_bounded(cx: &mut TestAppContext) {
    init_test(cx);
    let (gate, repository, oids) =
        setup_gated_blob_reads(cx, MAX_CONCURRENT_OBJECT_READS + 4).await;

    let reads = oids
        .iter()
        .map(|oid| repository.update(cx, |repository, cx| repository.load_blob_content(*oid, cx)))
        .collect::<Vec<_>>();
    cx.run_until_parked();

    assert_eq!(gate.peak_concurrent(), MAX_CONCURRENT_OBJECT_READS);
    assert_eq!(gate.waiting(), MAX_CONCURRENT_OBJECT_READS);

    gate.open();
    cx.run_until_parked();
    for read in reads {
        read.await.unwrap();
    }
}

#[gpui::test]
async fn test_cancelled_blob_read_releases_permit(cx: &mut TestAppContext) {
    init_test(cx);
    let (gate, repository, oids) =
        setup_gated_blob_reads(cx, MAX_CONCURRENT_OBJECT_READS + 1).await;

    let mut holding = oids[..MAX_CONCURRENT_OBJECT_READS]
        .iter()
        .map(|oid| repository.update(cx, |repository, cx| repository.load_blob_content(*oid, cx)))
        .collect::<Vec<_>>();
    cx.run_until_parked();
    assert_eq!(gate.waiting(), MAX_CONCURRENT_OBJECT_READS);

    // One more read can't get a permit, so it never reaches the backend.
    let blocked_oid = oids[MAX_CONCURRENT_OBJECT_READS];
    let _blocked = repository.update(cx, |repository, cx| {
        repository.load_blob_content(blocked_oid, cx)
    });
    cx.run_until_parked();
    assert!(!gate.is_waiting(blocked_oid));

    let cancelled_oid = oids[0];
    drop(holding.remove(0));
    cx.run_until_parked();
    assert!(gate.is_waiting(blocked_oid));
    assert!(!gate.is_waiting(cancelled_oid));
    assert_eq!(gate.waiting(), MAX_CONCURRENT_OBJECT_READS);
    assert_eq!(gate.peak_concurrent(), MAX_CONCURRENT_OBJECT_READS);

    gate.open();
    cx.run_until_parked();
}

#[gpui::test]
async fn test_commit_reads_do_not_wait_on_job_queue(cx: &mut TestAppContext) {
    init_test(cx);
    let (_gate, repository, oids) = setup_gated_blob_reads(cx, 1).await;
    let sha = oids[0].to_string();

    let (release_tx, release_rx) = oneshot::channel::<()>();
    let held = repository.update(cx, |repository, _| {
        repository.send_job("hold", None, move |_, _| async move {
            release_rx.await.ok();
        })
    });

    let details = repository.update(cx, |repository, cx| repository.show_commit(sha.clone(), cx));
    let diff = repository.update(cx, |repository, cx| {
        repository.load_commit_diff(sha.clone(), false, cx)
    });
    let mut by_ref = repository.update(cx, |repository, _| repository.show(sha.clone()));
    cx.run_until_parked();

    let details = details
        .now_or_never()
        .expect("show_commit waited on the job queue")
        .unwrap();
    assert_eq!(details.sha.as_ref(), sha);
    diff.now_or_never()
        .expect("load_commit_diff waited on the job queue")
        .unwrap();
    assert!(
        (&mut by_ref).now_or_never().is_none(),
        "show skipped the job queue"
    );

    release_tx.send(()).ok();
    held.await.unwrap();
    cx.run_until_parked();
    assert_eq!(by_ref.await.unwrap().unwrap().sha.as_ref(), sha);
}

#[gpui::test]
async fn test_commit_reads_share_object_read_limit(cx: &mut TestAppContext) {
    init_test(cx);
    let (gate, repository, oids) = setup_gated_blob_reads(cx, MAX_CONCURRENT_OBJECT_READS).await;
    let sha = oids[0].to_string();

    let _holding = oids
        .iter()
        .map(|oid| repository.update(cx, |repository, cx| repository.load_blob_content(*oid, cx)))
        .collect::<Vec<_>>();
    cx.run_until_parked();
    assert_eq!(gate.waiting(), MAX_CONCURRENT_OBJECT_READS);

    let mut details =
        repository.update(cx, |repository, cx| repository.show_commit(sha.clone(), cx));
    let mut diff = repository.update(cx, |repository, cx| {
        repository.load_commit_diff(sha, false, cx)
    });
    cx.run_until_parked();
    assert!(
        (&mut details).now_or_never().is_none(),
        "show_commit skipped the object read limit"
    );
    assert!(
        (&mut diff).now_or_never().is_none(),
        "load_commit_diff skipped the object read limit"
    );

    gate.release(oids[0]);
    cx.run_until_parked();
    details.await.unwrap();
    diff.await.unwrap();

    gate.open();
    cx.run_until_parked();
}

#[gpui::test]
async fn test_append_pattern_to_ignore_file_creates_and_deduplicates(cx: &mut TestAppContext) {
    let fs: Arc<dyn Fs> = FakeFs::new(cx.executor());
    let path = PathBuf::from("/root/.gitignore");

    // Appending to a non-existent file creates it with a trailing newline.
    super::append_pattern_to_ignore_file(fs.clone(), path.clone(), "build/".to_string())
        .await
        .unwrap();
    assert_eq!(fs.load(&path).await.unwrap(), "build/\n");

    // Appending the same pattern again is a no-op (deduplication).
    super::append_pattern_to_ignore_file(fs.clone(), path.clone(), "build/".to_string())
        .await
        .unwrap();
    assert_eq!(fs.load(&path).await.unwrap(), "build/\n");

    // Appending a distinct pattern adds it with a trailing newline.
    super::append_pattern_to_ignore_file(fs.clone(), path.clone(), "target/".to_string())
        .await
        .unwrap();
    assert_eq!(fs.load(&path).await.unwrap(), "build/\ntarget/\n");
}

#[gpui::test]
async fn test_append_pattern_adds_newline_before_pattern_when_missing(cx: &mut TestAppContext) {
    let fs: Arc<dyn Fs> = FakeFs::new(cx.executor());
    let path = PathBuf::from("/root/.gitignore");

    // Pre-populate the file without a trailing newline.
    fs.save(&path, &text::Rope::from("*.log"), text::LineEnding::Unix)
        .await
        .unwrap();

    // The new pattern must be written on its own line.
    super::append_pattern_to_ignore_file(fs.clone(), path.clone(), "build/".to_string())
        .await
        .unwrap();
    assert_eq!(fs.load(&path).await.unwrap(), "*.log\nbuild/\n");
}

#[test]
fn test_new_worktree_path_uses_posix_style_for_remote_paths() {
    let work_dir = Path::new("/home/user/dev/lsp-tests");
    let directory =
        worktrees_directory_for_repo(work_dir, "../worktrees", PathStyle::Unix).unwrap();
    let directory = PathStyle::Unix.join_path(&directory, "nimble-sky").unwrap();
    let path = PathStyle::Unix.join_path(&directory, "lsp-tests").unwrap();

    assert_eq!(
        path,
        PathBuf::from("/home/user/dev/worktrees/lsp-tests/nimble-sky/lsp-tests")
    );
}

#[test]
fn test_new_worktree_path_uses_windows_style_for_remote_paths_on_unix_host() {
    let snapshot = RepositorySnapshot::empty(
        RepositoryId(0),
        Path::new(r"C:\Users\user\dev\lsp-tests").into(),
        None,
        None,
        None,
        PathStyle::Windows,
    );
    let path = snapshot
        .path_for_new_linked_worktree("nimble-sky", "../worktrees")
        .unwrap();
    assert_eq!(
        path,
        PathBuf::from(r"C:\Users\user\dev\worktrees\lsp-tests\nimble-sky\lsp-tests")
    );
}

#[test]
fn test_new_worktree_path_from_windows_remote_linked_worktree_on_unix_host() {
    let snapshot = RepositorySnapshot::empty(
        RepositoryId(0),
        Path::new(r"C:\Users\user\dev\worktrees\lsp-tests\existing-worktree\lsp-tests").into(),
        Some(Path::new(r"C:\Users\user\dev\lsp-tests\.git\worktrees\existing-worktree").into()),
        Some(
            Path::new(r"C:\Users\user\dev\worktrees\lsp-tests\existing-worktree\lsp-tests\.git")
                .into(),
        ),
        Some(Path::new(r"C:\Users\user\dev\lsp-tests\.git").into()),
        PathStyle::Windows,
    );

    assert_eq!(
        snapshot.main_worktree_abs_path(),
        Some(Path::new(r"C:\Users\user\dev\lsp-tests"))
    );
    assert_eq!(
        snapshot
            .path_for_new_linked_worktree("nimble-sky", "../worktrees")
            .unwrap(),
        PathBuf::from(r"C:\Users\user\dev\worktrees\lsp-tests\nimble-sky\lsp-tests")
    );
}

fn verify_invariants(repository: &Repository) -> anyhow::Result<()> {
    match &repository.commit_data_handler {
        CommitDataHandlerState::Open(handler) => {
            verify_loading_entries_are_pending(repository, handler)?;
            verify_await_result_loading_entries_have_completion_senders(repository, handler)?;
            verify_pending_requests_are_loading(repository, handler)?;
            verify_completion_senders_are_await_result_loading(repository, handler)?;
            verify_completion_senders_are_pending(handler)?;
            verify_non_await_result_loading_entries_have_no_completion_sender(repository, handler)?;
            verify_loaded_entries_are_not_pending(repository, handler)?;
            verify_loaded_entries_have_no_completion_sender(repository, handler)?;
        }
        CommitDataHandlerState::Closed => {
            verify_closed_handler_invariants(repository)?;
        }
    }

    Ok(())
}

fn verify_loading_entries_are_pending(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for (sha, state) in &repository.commit_data {
        if matches!(state, CommitDataState::Loading(_)) {
            anyhow::ensure!(
                handler.pending_requests.contains(sha),
                "loading commit data for {sha} must be tracked in pending_requests"
            );
        }
    }

    Ok(())
}

fn verify_await_result_loading_entries_have_completion_senders(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for (sha, state) in &repository.commit_data {
        if matches!(state, CommitDataState::Loading(Some(_))) {
            anyhow::ensure!(
                handler.completion_senders.contains_key(sha),
                "await-result loading commit data for {sha} must have a completion sender"
            );
        }
    }

    Ok(())
}

fn verify_pending_requests_are_loading(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for sha in &handler.pending_requests {
        anyhow::ensure!(
            matches!(
                repository.commit_data.get(sha),
                Some(CommitDataState::Loading(_))
            ),
            "pending request for {sha} must correspond to loading commit data"
        );
    }

    Ok(())
}

fn verify_completion_senders_are_await_result_loading(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for sha in handler.completion_senders.keys() {
        anyhow::ensure!(
            matches!(
                repository.commit_data.get(sha),
                Some(CommitDataState::Loading(Some(_)))
            ),
            "completion sender for {sha} must correspond to await-result loading commit data"
        );
    }

    Ok(())
}

fn verify_completion_senders_are_pending(handler: &CommitDataHandler) -> anyhow::Result<()> {
    for sha in handler.completion_senders.keys() {
        anyhow::ensure!(
            handler.pending_requests.contains(sha),
            "completion sender for {sha} must also be tracked as pending"
        );
    }

    Ok(())
}

fn verify_non_await_result_loading_entries_have_no_completion_sender(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for (sha, state) in &repository.commit_data {
        if matches!(state, CommitDataState::Loading(None)) {
            anyhow::ensure!(
                !handler.completion_senders.contains_key(sha),
                "non-await-result loading commit data for {sha} must not have a completion sender"
            );
        }
    }

    Ok(())
}

fn verify_loaded_entries_are_not_pending(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for (sha, state) in &repository.commit_data {
        if matches!(state, CommitDataState::Loaded(_)) {
            anyhow::ensure!(
                !handler.pending_requests.contains(sha),
                "loaded commit data for {sha} must not still be pending"
            );
        }
    }

    Ok(())
}

fn verify_loaded_entries_have_no_completion_sender(
    repository: &Repository,
    handler: &CommitDataHandler,
) -> anyhow::Result<()> {
    for (sha, state) in &repository.commit_data {
        if matches!(state, CommitDataState::Loaded(_)) {
            anyhow::ensure!(
                !handler.completion_senders.contains_key(sha),
                "loaded commit data for {sha} must not keep a completion sender"
            );
        }
    }

    Ok(())
}

fn verify_closed_handler_invariants(repository: &Repository) -> anyhow::Result<()> {
    for (sha, state) in &repository.commit_data {
        anyhow::ensure!(
            !matches!(state, CommitDataState::Loading(_)),
            "closed handler must not keep loading commit data for {sha}"
        );
    }

    Ok(())
}

#[gpui::property_test(config = ProptestConfig {
    cases: 20,
    ..Default::default()
})]
async fn test_commit_data_random_invariants(
    #[strategy = any::<u64>()] seed: u64,
    #[strategy = gpui::proptest::collection::vec(0usize..2000, 1..200)] commit_indexes: Vec<usize>,
    #[strategy = gpui::proptest::collection::vec(any::<bool>(), 1..200)] await_results: Vec<bool>,
    #[strategy = gpui::proptest::collection::vec(0usize..2000, 0..200)] failing_commit_indexes: Vec<
        usize,
    >,
    #[strategy = gpui::proptest::collection::vec(0usize..2000, 0..200)] missing_commit_indexes: Vec<
        usize,
    >,
    cx: &mut TestAppContext,
) {
    init_test(cx);
    let mut rng = StdRng::seed_from_u64(seed);

    let commit_shas = (0..2000).map(|_| Oid::random(&mut rng)).collect::<Vec<_>>();
    let failing_shas = failing_commit_indexes
        .into_iter()
        .map(|index| commit_shas[index % commit_shas.len()])
        .collect::<HashSet<_>>();
    let missing_shas = missing_commit_indexes
        .into_iter()
        .map(|index| commit_shas[index % commit_shas.len()])
        .collect::<HashSet<_>>();
    let commit_data = commit_shas
        .iter()
        .filter(|sha| !missing_shas.contains(sha))
        .map(|sha| {
            (
                CommitData {
                    sha: *sha,
                    parents: SmallVec::new(),
                    author_name: SharedString::from(format!("Author {sha}")),
                    author_email: SharedString::from(format!("{sha}@example.com")),
                    commit_timestamp: rng.random_range(0..10_000),
                    subject: SharedString::from(format!("Subject {sha}")),
                    message: SharedString::from(format!("Subject {sha}\n\nBody for {sha}")),
                },
                failing_shas.contains(sha),
            )
        })
        .collect::<Vec<_>>();
    let expected_loaded_shas = commit_indexes
        .iter()
        .map(|index| commit_shas[index % commit_shas.len()])
        .filter(|sha| !failing_shas.contains(sha) && !missing_shas.contains(sha))
        .collect::<HashSet<_>>();

    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        Path::new("/project"),
        json!({
            ".git": {},
            "file.txt": "content",
        }),
    )
    .await;
    fs.set_commit_data(Path::new("/project/.git"), commit_data);

    let project = Project::test(fs.clone(), [Path::new("/project")], cx).await;
    project
        .update(cx, |project, cx| project.git_scans_complete(cx))
        .await;

    let repository = project.read_with(cx, |project, cx| {
        project
            .active_repository(cx)
            .expect("should have a repository")
    });

    cx.update(|cx| {
        cx.observe(&repository, |repo, cx| {
            verify_invariants(repo.read(cx))
                .context("Invariant weren't held after a cx.notify")
                .unwrap();
        })
    })
    .detach();

    let mut next_step = 0;
    while next_step < commit_indexes.len() {
        let remaining_steps = commit_indexes.len() - next_step;
        let chunk_size = rng.random_range(1..=remaining_steps.min(16));
        let chunk_end = next_step + chunk_size;

        for step in next_step..chunk_end {
            let sha = commit_shas[commit_indexes[step] % commit_shas.len()];
            let await_result = await_results[step % await_results.len()];

            repository.update(cx, |repository, cx| {
                repository.fetch_commit_data(sha, await_result, cx);
                verify_invariants(repository)
                    .with_context(|| {
                        format!(
                            "commit data invariant violation after step {} for sha {}",
                            step + 1,
                            sha,
                        )
                    })
                    .unwrap();
            });
        }

        cx.run_until_parked();
        repository.read_with(cx, |repository, _cx| {
            verify_invariants(repository)
                .with_context(|| {
                    format!(
                        "commit data invariant violation after draining through step {}",
                        chunk_end,
                    )
                })
                .unwrap();
        });

        next_step = chunk_end;
    }

    cx.run_until_parked();
    repository.read_with(cx, |repository, _cx| {
        verify_invariants(repository)
            .with_context(|| "commit data invariant violation after final drain".to_string())
            .unwrap();

        let loaded_shas = repository
            .commit_data
            .iter()
            .filter_map(|(sha, state)| match state {
                CommitDataState::Loaded(_) => Some(*sha),
                CommitDataState::Loading(_) => None,
            })
            .collect::<HashSet<_>>();
        let missing_loaded_shas = expected_loaded_shas
            .difference(&loaded_shas)
            .copied()
            .collect::<Vec<_>>();
        let unexpected_loaded_shas = loaded_shas
            .difference(&expected_loaded_shas)
            .copied()
            .collect::<Vec<_>>();
        assert!(
            missing_loaded_shas.is_empty() && unexpected_loaded_shas.is_empty(),
            "loaded commit data SHAs after final drain did not match expectation. missing: {:?}, unexpected: {:?}",
            missing_loaded_shas,
            unexpected_loaded_shas,
        );
    });
}

fn repo_paths(paths: &[&str]) -> Vec<RepoPath> {
    paths.iter().map(repo_path).collect()
}

#[test]
fn coalesce_repo_paths_keeps_root_only() {
    let coalesced = GitStore::coalesce_repo_paths(repo_paths(&["", "src", "src/lib.rs"]));

    assert_eq!(coalesced, repo_paths(&[""]));
}

#[test]
fn coalesce_repo_paths_keeps_existing_ancestors() {
    let coalesced = GitStore::coalesce_repo_paths(repo_paths(&[
        "src",
        "src/lib.rs",
        "src/nested/file.rs",
        "tests/test.rs",
    ]));

    assert_eq!(coalesced, repo_paths(&["src", "tests/test.rs"]));
}

#[test]
fn coalesce_repo_paths_does_not_invent_missing_parents() {
    let coalesced = GitStore::coalesce_repo_paths(repo_paths(&[
        "submodule/a.txt",
        "submodule/nested/b.txt",
        "top_level.rs",
    ]));

    assert_eq!(
        coalesced,
        repo_paths(&["submodule/a.txt", "submodule/nested/b.txt", "top_level.rs"])
    );
}
