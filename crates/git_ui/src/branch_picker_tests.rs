use std::collections::HashSet;

use super::*;
use git::repository::{CommitSummary, Remote, Upstream, UpstreamTracking, UpstreamTrackingStatus};
use gpui::{AppContext, TestAppContext, VisualTestContext};
use project::{FakeFs, Project};
use rand::{Rng, rngs::StdRng};
use serde_json::json;
use settings::SettingsStore;
use util::path;
use workspace::MultiWorkspace;

fn init_test(cx: &mut TestAppContext) {
    cx.update(|cx| {
        let settings_store = SettingsStore::test(cx);
        cx.set_global(settings_store);
        theme_settings::init(theme::LoadThemes::JustBase, cx);
        editor::init(cx);
    });
}

fn create_test_branch(
    name: &str,
    is_head: bool,
    remote_name: Option<&str>,
    timestamp: Option<i64>,
) -> Branch {
    create_test_branch_with_upstream(name, is_head, remote_name, timestamp, None)
}

fn create_test_branch_with_upstream(
    name: &str,
    is_head: bool,
    remote_name: Option<&str>,
    timestamp: Option<i64>,
    upstream_ref_name: Option<&str>,
) -> Branch {
    let ref_name = match remote_name {
        Some(remote_name) => format!("refs/remotes/{remote_name}/{name}"),
        None => format!("refs/heads/{name}"),
    };

    Branch {
        is_head,
        ref_name: ref_name.into(),
        upstream: upstream_ref_name.map(|ref_name| Upstream {
            ref_name: ref_name.into(),
            tracking: UpstreamTracking::Tracked(UpstreamTrackingStatus {
                ahead: 0,
                behind: 0,
            }),
        }),
        most_recent_commit: timestamp.map(|ts| CommitSummary {
            sha: "abc123".into(),
            commit_timestamp: ts,
            author_name: "Test Author".into(),
            subject: "Test commit".into(),
            has_parent: true,
        }),
    }
}

fn create_test_branches() -> Vec<Branch> {
    vec![
        create_test_branch("main", true, None, Some(1000)),
        create_test_branch("feature-auth", false, None, Some(900)),
        create_test_branch("feature-ui", false, None, Some(800)),
        create_test_branch("develop", false, None, Some(700)),
    ]
}

#[test]
fn test_select_branch_shows_tracked_remotes_and_prioritizes_active_remote_branches() {
    let selected_branch = SharedString::from("origin/main");
    let branches: Arc<[Branch]> = Arc::from([
        create_test_branch_with_upstream(
            "feature",
            true,
            None,
            Some(1200),
            Some("refs/remotes/origin/feature"),
        ),
        create_test_branch_with_upstream(
            "main",
            false,
            None,
            Some(1100),
            Some("refs/remotes/origin/main"),
        ),
        create_test_branch("main", false, Some("origin"), Some(1000)),
        create_test_branch("feature", false, Some("origin"), Some(900)),
        create_test_branch("topic", false, Some("origin"), Some(850)),
        create_test_branch("main", false, Some("fork"), Some(800)),
    ]);

    let checkout_branches = process_branches(&branches, true);
    assert!(
        checkout_branches
            .iter()
            .all(|branch| branch.name() != "origin/main" && branch.name() != "origin/feature"),
        "remote branches tracked by a local branch should be collapsed when checking out"
    );

    let processed_branches = process_branches(&branches, false);
    assert_eq!(
        processed_branches.len(),
        branches.len(),
        "no branches should be filtered out when selecting a branch"
    );
    assert!(
        processed_branches
            .iter()
            .any(|branch| branch.name() == "origin/main"),
        "remote branches should be selectable even when a local branch tracks them"
    );

    let mut entries = processed_branches
        .into_iter()
        .map(|branch| Entry::Branch {
            branch,
            positions: Vec::new(),
        })
        .collect::<Vec<_>>();
    let selection_context = BranchSelectionContext {
        selected_branch: Some(selected_branch),
        active_branch_ref_name: Some("refs/heads/feature".into()),
        active_branch_upstream_ref_name: Some("refs/remotes/origin/feature".into()),
        active_branch_remote_name: Some("origin".into()),
    };

    sort_branch_entries(&mut entries, Some(&selection_context));

    let ordered_branch_names = entries.iter().map(Entry::name).collect::<Vec<_>>();
    assert_eq!(ordered_branch_names.first(), Some(&"origin/main"));
    assert!(
        entries
            .windows(2)
            .filter(|entries| {
                entries[0].as_branch().map(Branch::is_remote)
                    != entries[1].as_branch().map(Branch::is_remote)
            })
            .count()
            <= 1,
        "local and remote branches should each form a contiguous section"
    );
    assert!(
        ordered_branch_names
            .iter()
            .position(|name| *name == "origin/topic")
            < ordered_branch_names
                .iter()
                .position(|name| *name == "fork/main"),
        "branches on the active branch's remote should be prioritized within their section"
    );
}

async fn init_branch_list_test(
    repository: Option<Entity<Repository>>,
    branches: Vec<Branch>,
    cx: &mut TestAppContext,
) -> (Entity<BranchList>, VisualTestContext) {
    let fs = FakeFs::new(cx.executor());
    let project = Project::test(fs, [], cx).await;

    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window_handle
        .read_with(cx, |mw, _| mw.workspace().clone())
        .unwrap();

    let branch_list = window_handle
        .update(cx, |_multi_workspace, window, cx| {
            cx.new(|cx| {
                let mut delegate = BranchListDelegate::new(
                    workspace.downgrade(),
                    repository,
                    BranchListStyle::Modal,
                    BranchSelectionBehavior::Checkout,
                    cx,
                );
                delegate.all_branches = branches;
                let picker = cx.new(|cx| Picker::uniform_list(delegate, window, cx));
                let picker_focus_handle = picker.focus_handle(cx);
                picker.update(cx, |picker, _| {
                    picker.delegate.focus_handle = picker_focus_handle.clone();
                });

                let _subscription = cx.subscribe(&picker, |_, _, _, cx| {
                    cx.emit(DismissEvent);
                });

                BranchList {
                    picker,
                    picker_focus_handle,
                    _subscriptions: vec![_subscription],
                    embedded: false,
                }
            })
        })
        .unwrap();

    let cx = VisualTestContext::from_window(window_handle.into(), cx);

    (branch_list, cx)
}

async fn init_fake_repository_with_fs(
    cx: &mut TestAppContext,
) -> (Arc<FakeFs>, Entity<Project>, Entity<Repository>) {
    let fs = FakeFs::new(cx.executor());
    fs.insert_tree(
        path!("/dir"),
        json!({
            ".git": {},
            "file.txt": "buffer_text".to_string()
        }),
    )
    .await;
    fs.set_head_for_repo(
        path!("/dir/.git").as_ref(),
        &[("file.txt", "test".to_string())],
        "deadbeef",
    );
    fs.set_index_for_repo(
        path!("/dir/.git").as_ref(),
        &[("file.txt", "index_text".to_string())],
    );

    let project = Project::test(fs.clone(), [path!("/dir").as_ref()], cx).await;
    let repository = cx.read(|cx| project.read(cx).active_repository(cx));

    (fs, project, repository.unwrap())
}

async fn init_fake_repository(cx: &mut TestAppContext) -> (Entity<Project>, Entity<Repository>) {
    let (_, project, repository) = init_fake_repository_with_fs(cx).await;
    (project, repository)
}

#[gpui::test]
async fn test_update_branch_matches_with_query(cx: &mut TestAppContext) {
    init_test(cx);

    let branches = create_test_branches();
    let (branch_list, mut ctx) = init_branch_list_test(None, branches, cx).await;
    let cx = &mut ctx;

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            let query = "feature".to_string();
            branch_list.picker.update(cx, |picker, cx| {
                picker.delegate.update_matches(query, window, cx)
            })
        })
        .await;
    cx.run_until_parked();

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            // Should have 2 existing branches + 1 "create new branch" entry = 3 total
            assert_eq!(picker.delegate.matches.len(), 3);
            assert!(
                picker
                    .delegate
                    .matches
                    .iter()
                    .any(|m| m.name() == "feature-auth")
            );
            assert!(
                picker
                    .delegate
                    .matches
                    .iter()
                    .any(|m| m.name() == "feature-ui")
            );
            // Verify the last entry is the "create new branch" option
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(last_match.is_new_branch());
        })
    });

    for branch_filter in [BranchFilter::Local, BranchFilter::Remote] {
        branch_list
            .update_in(cx, |branch_list, window, cx| {
                branch_list.picker.update(cx, |picker, cx| {
                    picker.delegate.branch_filter = branch_filter;
                    picker
                        .delegate
                        .update_matches(String::from("missing-branch"), window, cx)
                })
            })
            .await;
        cx.run_until_parked();

        branch_list.update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                assert!(
                    picker.delegate.render_header(window, cx).is_none(),
                    "create-only results should not be shown under a branch section header"
                );
                assert!(matches!(
                    picker.delegate.matches.as_slice(),
                    [Entry::NewBranch { .. }]
                ));
            })
        });
    }

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker.delegate.branch_filter = BranchFilter::Remote;
                picker
                    .delegate
                    .update_matches(String::from("feature-ui"), window, cx)
            })
        })
        .await;
    cx.run_until_parked();

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            assert!(
                picker.delegate.matches.is_empty(),
                "an exact branch hidden by the active filter should not be offered for creation"
            );
        })
    });

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .update_matches(String::from("feature-u"), window, cx)
            })
        })
        .await;
    cx.run_until_parked();

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            assert!(matches!(
                picker.delegate.matches.as_slice(),
                [Entry::NewBranch { .. }]
            ));
        })
    });
}

async fn update_branch_list_matches_with_empty_query(
    branch_list: &Entity<BranchList>,
    cx: &mut VisualTestContext,
) {
    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker.delegate.update_matches(String::new(), window, cx)
            })
        })
        .await;
    cx.run_until_parked();
}

#[gpui::test]
async fn test_delete_branch(cx: &mut TestAppContext) {
    init_test(cx);
    let (_project, repository) = init_fake_repository(cx).await;

    let branches = create_test_branches();

    let branch_names = branches
        .iter()
        .map(|branch| branch.name().to_string())
        .collect::<Vec<String>>();
    let repo = repository.clone();
    cx.spawn(async move |mut cx| {
        for branch in branch_names {
            repo.update(&mut cx, |repo, _| repo.create_branch(branch, None))
                .await
                .unwrap()
                .unwrap();
        }
    })
    .await;
    cx.run_until_parked();

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;

    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    let branch_to_delete = branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            assert_eq!(picker.delegate.matches.len(), 4);
            let branch_to_delete = picker.delegate.matches.get(1).unwrap().name().to_string();
            picker.delegate.delete_at(1, false, window, cx);
            branch_to_delete
        })
    });
    cx.run_until_parked();

    let expected_branches = ["main", "feature-auth", "feature-ui", "develop"]
        .into_iter()
        .filter(|name| name != &branch_to_delete)
        .collect::<HashSet<_>>();
    let repo_branches = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.branches())
            })
        })
        .await
        .unwrap()
        .unwrap()
        .branches;
    let repo_branches = repo_branches
        .iter()
        .map(|b| b.name())
        .collect::<HashSet<_>>();
    assert_eq!(&repo_branches, &expected_branches);

    branch_list.update(cx, move |branch_list, cx| {
        branch_list.picker.update(cx, move |picker, _cx| {
            assert_eq!(picker.delegate.matches.len(), 3);
            let branches = picker
                .delegate
                .matches
                .iter()
                .map(|be| be.name())
                .collect::<HashSet<_>>();
            assert_eq!(branches, expected_branches);
        })
    });
}

#[gpui::test]
async fn test_delete_unmerged_branch_prompts_for_force_delete(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, _project, repository) = init_fake_repository_with_fs(cx).await;

    let branches = create_test_branches();
    let branch_names = branches
        .iter()
        .map(|branch| branch.name().to_string())
        .collect::<Vec<String>>();
    let repo = repository.clone();
    cx.spawn(async move |mut cx| {
        for branch in branch_names {
            repo.update(&mut cx, |repo, _| repo.create_branch(branch, None))
                .await
                .unwrap()
                .unwrap();
        }
    })
    .await;
    cx.run_until_parked();

    let branch_to_delete = "feature-auth";
    fs.with_git_state(path!("/dir/.git").as_ref(), true, |state| {
        state
            .branches_requiring_force_delete
            .insert(branch_to_delete.to_string());
    })
    .expect("failed to mark test branch as requiring force delete");

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;
    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            let branch_index = picker
                .delegate
                .matches
                .iter()
                .position(|entry| entry.name() == branch_to_delete)
                .unwrap();
            picker.delegate.delete_at(branch_index, false, window, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());

    cx.simulate_prompt_answer("Force Delete");
    cx.run_until_parked();

    let repo_branches = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.branches())
            })
        })
        .await
        .unwrap()
        .unwrap()
        .branches;
    assert!(
        repo_branches
            .iter()
            .all(|branch| branch.name() != branch_to_delete)
    );
}

#[gpui::test]
async fn test_delete_unmerged_branch_cancel_keeps_branch(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, _project, repository) = init_fake_repository_with_fs(cx).await;

    let branches = create_test_branches();
    let branch_names = branches
        .iter()
        .map(|branch| branch.name().to_string())
        .collect::<Vec<String>>();
    let repo = repository.clone();
    cx.spawn(async move |mut cx| {
        for branch in branch_names {
            repo.update(&mut cx, |repo, _| repo.create_branch(branch, None))
                .await
                .unwrap()
                .unwrap();
        }
    })
    .await;
    cx.run_until_parked();

    let branch_to_delete = "feature-auth";
    fs.with_git_state(path!("/dir/.git").as_ref(), true, |state| {
        state
            .branches_requiring_force_delete
            .insert(branch_to_delete.to_string());
    })
    .expect("failed to mark test branch as requiring force delete");

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;
    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    let initial_match_count = branch_list.update(cx, |branch_list, cx| {
        branch_list
            .picker
            .update(cx, |picker, _| picker.delegate.matches.len())
    });

    branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            let branch_index = picker
                .delegate
                .matches
                .iter()
                .position(|entry| entry.name() == branch_to_delete)
                .unwrap();
            picker.delegate.delete_at(branch_index, false, window, cx);
        })
    });
    cx.run_until_parked();
    assert!(cx.has_pending_prompt());

    cx.simulate_prompt_answer("Cancel");
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());

    let repo_branches = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.branches())
            })
        })
        .await
        .unwrap()
        .unwrap()
        .branches;
    assert!(
        repo_branches
            .iter()
            .any(|branch| branch.name() == branch_to_delete),
        "branch should still exist after cancelling the force-delete prompt"
    );

    let final_match_count = branch_list.update(cx, |branch_list, cx| {
        branch_list
            .picker
            .update(cx, |picker, _| picker.delegate.matches.len())
    });
    assert_eq!(
        initial_match_count, final_match_count,
        "picker matches should be unchanged after cancel"
    );
}

#[gpui::test]
async fn test_force_delete_click_deletes_branch_without_prompt(cx: &mut TestAppContext) {
    init_test(cx);
    let (fs, _project, repository) = init_fake_repository_with_fs(cx).await;

    let branches = create_test_branches();
    let branch_names = branches
        .iter()
        .map(|branch| branch.name().to_string())
        .collect::<Vec<String>>();
    let repo = repository.clone();
    cx.spawn(async move |mut cx| {
        for branch in branch_names {
            repo.update(&mut cx, |repo, _| repo.create_branch(branch, None))
                .await
                .unwrap()
                .unwrap();
        }
    })
    .await;
    cx.run_until_parked();

    let branch_to_delete = "feature-auth";
    fs.with_git_state(path!("/dir/.git").as_ref(), true, |state| {
        state
            .branches_requiring_force_delete
            .insert(branch_to_delete.to_string());
    })
    .expect("failed to mark test branch as requiring force delete");

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;
    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            picker.delegate.modifiers = Modifiers::alt();
            let branch_index = picker
                .delegate
                .matches
                .iter()
                .position(|entry| entry.name() == branch_to_delete)
                .unwrap();
            picker.delegate.delete_at(branch_index, true, window, cx);
        })
    });
    cx.run_until_parked();
    assert!(!cx.has_pending_prompt());

    let repo_branches = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.branches())
            })
        })
        .await
        .unwrap()
        .unwrap()
        .branches;
    assert!(
        repo_branches
            .iter()
            .all(|branch| branch.name() != branch_to_delete)
    );
}

#[gpui::test]
async fn test_delete_remote_branch(cx: &mut TestAppContext) {
    init_test(cx);
    let (_project, repository) = init_fake_repository(cx).await;
    let branches = vec![
        create_test_branch("main", true, Some("origin"), Some(1000)),
        create_test_branch("feature-auth", false, Some("origin"), Some(900)),
        create_test_branch("feature-ui", false, Some("fork"), Some(800)),
        create_test_branch("develop", false, Some("private"), Some(700)),
    ];

    let branch_names = branches
        .iter()
        .map(|branch| branch.name().to_string())
        .collect::<Vec<String>>();
    let repo = repository.clone();
    cx.spawn(async move |mut cx| {
        for branch in branch_names {
            repo.update(&mut cx, |repo, _| repo.create_branch(branch, None))
                .await
                .unwrap()
                .unwrap();
        }
    })
    .await;
    cx.run_until_parked();

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;
    // Enable remote filter
    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            picker.delegate.branch_filter = BranchFilter::Remote;
        });
    });
    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    // Check matches, it should match all existing branches and no option to create new branch
    let branch_to_delete = branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            assert_eq!(picker.delegate.matches.len(), 4);
            let branch_to_delete = picker.delegate.matches.get(1).unwrap().name().to_string();
            picker.delegate.delete_at(1, false, window, cx);
            branch_to_delete
        })
    });
    cx.run_until_parked();

    let expected_branches = [
        "origin/main",
        "origin/feature-auth",
        "fork/feature-ui",
        "private/develop",
    ]
    .into_iter()
    .filter(|name| name != &branch_to_delete)
    .collect::<HashSet<_>>();
    let repo_branches = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.branches())
            })
        })
        .await
        .unwrap()
        .unwrap()
        .branches;
    let repo_branches = repo_branches
        .iter()
        .map(|b| b.name())
        .collect::<HashSet<_>>();
    assert_eq!(&repo_branches, &expected_branches);

    // Check matches, it should match one less branch than before
    branch_list.update(cx, move |branch_list, cx| {
        branch_list.picker.update(cx, move |picker, _cx| {
            assert_eq!(picker.delegate.matches.len(), 3);
            let branches = picker
                .delegate
                .matches
                .iter()
                .map(|be| be.name())
                .collect::<HashSet<_>>();
            assert_eq!(branches, expected_branches);
        })
    });
}

#[gpui::test]
async fn test_branch_filter_shows_all_local_and_remote_branches(cx: &mut TestAppContext) {
    init_test(cx);

    let branches = vec![
        create_test_branch("main", true, Some("origin"), Some(1000)),
        create_test_branch("feature-auth", false, Some("fork"), Some(900)),
        create_test_branch("feature-ui", false, None, Some(800)),
        create_test_branch("develop", false, None, Some(700)),
    ];

    let (branch_list, mut ctx) = init_branch_list_test(None, branches, cx).await;
    let cx = &mut ctx;

    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            assert_eq!(picker.delegate.matches.len(), 4);

            let branches = picker
                .delegate
                .matches
                .iter()
                .map(|be| be.name())
                .collect::<HashSet<_>>();
            assert_eq!(
                branches,
                ["origin/main", "fork/feature-auth", "feature-ui", "develop"]
                    .into_iter()
                    .collect::<HashSet<_>>()
            );

            // Locals should be listed before remotes.
            let ordered = picker
                .delegate
                .matches
                .iter()
                .map(|be| be.name())
                .collect::<Vec<_>>();
            assert_eq!(
                ordered,
                vec!["feature-ui", "develop", "origin/main", "fork/feature-auth"]
            );

            // Verify the last entry is NOT the "create new branch" option
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(!last_match.is_new_branch());
            assert!(!last_match.is_new_url());
        })
    });

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            picker.delegate.branch_filter = BranchFilter::Local;
        })
    });

    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            assert_eq!(
                picker
                    .delegate
                    .matches
                    .iter()
                    .map(|entry| entry.name())
                    .collect::<HashSet<_>>(),
                ["feature-ui", "develop"].into_iter().collect()
            );
            picker.delegate.branch_filter = BranchFilter::Remote;
        })
    });

    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            assert_eq!(picker.delegate.matches.len(), 2);
            let branches = picker
                .delegate
                .matches
                .iter()
                .map(|be| be.name())
                .collect::<HashSet<_>>();
            assert_eq!(
                branches,
                ["origin/main", "fork/feature-auth"]
                    .into_iter()
                    .collect::<HashSet<_>>()
            );

            // Verify the last entry is NOT the "create new branch" option
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(!last_match.is_new_url());
        })
    });

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker.delegate.branch_filter = BranchFilter::Remote;
                picker
                    .delegate
                    .update_matches(String::from("fork"), window, cx)
            })
        })
        .await;
    cx.run_until_parked();

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            // Should have 1 existing branch + 1 "create new branch" entry = 2 total
            assert_eq!(picker.delegate.matches.len(), 2);
            assert!(
                picker
                    .delegate
                    .matches
                    .iter()
                    .any(|m| m.name() == "fork/feature-auth")
            );
            // Verify the last entry is the "create new branch" option
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(last_match.is_new_branch());
        })
    });
}

#[gpui::test]
async fn test_branch_filter_is_restored_for_new_pickers(cx: &mut TestAppContext) {
    init_test(cx);
    cx.update(|cx| cx.set_global(GlobalBranchFilter(BranchFilter::Local)));

    let (branch_list, mut ctx) = init_branch_list_test(None, create_test_branches(), cx).await;
    branch_list.update(&mut ctx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _| {
            assert!(picker.delegate.branch_filter == BranchFilter::Local);
        });
    });
}

#[test]
fn test_branch_filter_cycle() {
    assert!(BranchFilter::All.next() == BranchFilter::Local);
    assert!(BranchFilter::Local.next() == BranchFilter::Remote);
    assert!(BranchFilter::Remote.next() == BranchFilter::All);
}

#[gpui::test]
async fn test_select_picker_lists_remote_branch_tracked_by_local_branch(cx: &mut TestAppContext) {
    init_test(cx);
    let (project, repository) = init_fake_repository(cx).await;
    cx.run_until_parked();

    // Local `main` tracks `origin/main`; the two can point to different
    // commits, so both must be offered when picking a diff base.
    let branches = vec![
        create_test_branch_with_upstream(
            "main",
            true,
            None,
            Some(1000),
            Some("refs/remotes/origin/main"),
        ),
        create_test_branch("main", false, Some("origin"), Some(900)),
    ];
    repository.update(cx, |repository, cx| {
        repository.set_branch_list_for_test(branches, cx);
    });

    let window_handle = cx.add_window(|window, cx| MultiWorkspace::test_new(project, window, cx));
    let workspace = window_handle
        .read_with(cx, |multi_workspace, _| multi_workspace.workspace().clone())
        .unwrap();

    let checkout_list = window_handle
        .update(cx, |_, window, cx| {
            cx.new(|cx| {
                BranchList::new(
                    workspace.downgrade(),
                    Some(repository.clone()),
                    BranchListStyle::Modal,
                    rems(34.),
                    window,
                    cx,
                )
            })
        })
        .unwrap();
    let select_list = window_handle
        .update(cx, |_, window, cx| {
            cx.new(|cx| {
                BranchList::new_select(
                    workspace.downgrade(),
                    Some(repository.clone()),
                    BranchListStyle::Modal,
                    rems(34.),
                    Some("main".into()),
                    Arc::new(|_: Branch, _: &mut Window, _: &mut App| {}),
                    window,
                    cx,
                )
            })
        })
        .unwrap();

    let mut ctx = VisualTestContext::from_window(window_handle.into(), cx);
    let cx = &mut ctx;

    update_branch_list_matches_with_empty_query(&checkout_list, cx).await;
    checkout_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            let names = picker
                .delegate
                .matches
                .iter()
                .map(Entry::name)
                .collect::<Vec<_>>();
            assert_eq!(
                names,
                vec!["main"],
                "the checkout picker should collapse remote branches tracked by a local branch"
            );
        })
    });

    update_branch_list_matches_with_empty_query(&select_list, cx).await;
    select_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            let names = picker
                .delegate
                .matches
                .iter()
                .map(Entry::name)
                .collect::<HashSet<_>>();
            assert_eq!(
                names,
                ["main", "origin/main"].into_iter().collect::<HashSet<_>>(),
                "the select picker should offer both a local branch and its remote upstream"
            );
        })
    });
}

#[gpui::test]
async fn test_new_branch_creation_with_query(cx: &mut TestAppContext) {
    const MAIN_BRANCH: &str = "main";
    const FEATURE_BRANCH: &str = "feature";
    const NEW_BRANCH: &str = "new-feature-branch";

    init_test(cx);
    let (_project, repository) = init_fake_repository(cx).await;

    let branches = vec![
        create_test_branch(MAIN_BRANCH, true, None, Some(1000)),
        create_test_branch(FEATURE_BRANCH, false, None, Some(900)),
    ];

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                // Surrounding the branch with whitespace allows us to then
                // assert that this whitespace is trimmed away.
                picker
                    .delegate
                    .update_matches(format!(" {NEW_BRANCH} "), window, cx)
            })
        })
        .await;

    cx.run_until_parked();

    branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(last_match.is_new_branch());
            assert_eq!(last_match.name(), NEW_BRANCH);
            // State is NewBranch because no existing branches fuzzy-match the query
            assert!(matches!(picker.delegate.state, PickerState::NewBranch));
            picker.delegate.confirm(false, window, cx);
        })
    });
    cx.run_until_parked();

    let branches = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.branches())
            })
        })
        .await
        .unwrap()
        .unwrap()
        .branches;

    let new_branch = branches
        .into_iter()
        .find(|branch| branch.name() == NEW_BRANCH)
        .expect("new-feature-branch should exist");
    assert_eq!(
        new_branch.ref_name.as_ref(),
        &format!("refs/heads/{NEW_BRANCH}"),
        "branch ref_name should not have duplicate refs/heads/ prefix"
    );
}

#[test]
fn test_normalize_branch_name() {
    assert_eq!(normalize_branch_name(" branch-name "), "branch-name");
    assert_eq!(normalize_branch_name("branch name"), "branch-name");
    assert_eq!(normalize_branch_name("  branch  name  "), "branch--name");
}

#[gpui::test]
async fn test_remote_url_detection_https(cx: &mut TestAppContext) {
    init_test(cx);
    let (_project, repository) = init_fake_repository(cx).await;
    let branches = vec![create_test_branch("main", true, None, Some(1000))];

    let (branch_list, mut ctx) = init_branch_list_test(repository.into(), branches, cx).await;
    let cx = &mut ctx;

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                let query = "https://github.com/user/repo.git".to_string();
                picker.delegate.update_matches(query, window, cx)
            })
        })
        .await;

    cx.run_until_parked();

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                let last_match = picker.delegate.matches.last().unwrap();
                assert!(last_match.is_new_url());
                assert!(matches!(picker.delegate.state, PickerState::NewRemote));
                picker.delegate.confirm(false, window, cx);
                assert_eq!(picker.delegate.matches.len(), 0);
                if let PickerState::CreateRemote(remote_url) = &picker.delegate.state
                    && remote_url.as_ref() == "https://github.com/user/repo.git"
                {
                } else {
                    panic!("wrong picker state");
                }
                picker
                    .delegate
                    .update_matches("my_new_remote".to_string(), window, cx)
            })
        })
        .await;

    cx.run_until_parked();

    branch_list.update_in(cx, |branch_list, window, cx| {
        branch_list.picker.update(cx, |picker, cx| {
            assert_eq!(picker.delegate.matches.len(), 1);
            assert!(matches!(
                picker.delegate.matches.first(),
                Some(Entry::NewRemoteName { name, url })
                    if name == "my_new_remote" && url.as_ref() == "https://github.com/user/repo.git"
            ));
            picker.delegate.confirm(false, window, cx);
        })
    });
    cx.run_until_parked();

    // List remotes
    let remotes = branch_list
        .update(cx, |branch_list, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .repo
                    .as_ref()
                    .unwrap()
                    .update(cx, |repo, _cx| repo.get_remotes(None, false))
            })
        })
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        remotes,
        vec![Remote {
            name: SharedString::from("my_new_remote")
        }]
    );
}

#[gpui::test]
async fn test_confirm_remote_url_transitions(cx: &mut TestAppContext) {
    init_test(cx);

    let branches = vec![create_test_branch("main_branch", true, None, Some(1000))];
    let (branch_list, mut ctx) = init_branch_list_test(None, branches, cx).await;
    let cx = &mut ctx;

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                let query = "https://github.com/user/repo.git".to_string();
                picker.delegate.update_matches(query, window, cx)
            })
        })
        .await;
    cx.run_until_parked();

    // Try to create a new remote but cancel in the middle of the process
    branch_list
        .update_in(cx, |branch_list, window, cx| {
            branch_list.picker.update(cx, |picker, cx| {
                picker.delegate.selected_index = picker.delegate.matches.len() - 1;
                picker.delegate.confirm(false, window, cx);

                assert!(matches!(
                    picker.delegate.state,
                    PickerState::CreateRemote(_)
                ));
                if let PickerState::CreateRemote(ref url) = picker.delegate.state {
                    assert_eq!(url.as_ref(), "https://github.com/user/repo.git");
                }
                assert_eq!(picker.delegate.matches.len(), 0);
                picker.delegate.dismissed(window, cx);
                assert!(matches!(picker.delegate.state, PickerState::List));
                let query = "main".to_string();
                picker.delegate.update_matches(query, window, cx)
            })
        })
        .await;
    cx.run_until_parked();

    // Try to search a branch again to see if the state is restored properly
    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            // Should have 1 existing branch + 1 "create new branch" entry = 2 total
            assert_eq!(picker.delegate.matches.len(), 2);
            assert!(
                picker
                    .delegate
                    .matches
                    .iter()
                    .any(|m| m.name() == "main_branch")
            );
            // Verify the last entry is the "create new branch" option
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(last_match.is_new_branch());
        })
    });
}

#[gpui::test]
async fn test_confirm_remote_url_does_not_dismiss(cx: &mut TestAppContext) {
    const REMOTE_URL: &str = "https://github.com/user/repo.git";

    init_test(cx);
    let branches = vec![create_test_branch("main", true, None, Some(1000))];

    let (branch_list, mut ctx) = init_branch_list_test(None, branches, cx).await;
    let cx = &mut ctx;

    let subscription = cx.update(|_, cx| {
        cx.subscribe(&branch_list, |_, _: &DismissEvent, _| {
            panic!("DismissEvent should not be emitted when confirming a remote URL");
        })
    });

    branch_list
        .update_in(cx, |branch_list, window, cx| {
            window.focus(&branch_list.picker_focus_handle, cx);
            assert!(
                branch_list.picker_focus_handle.is_focused(window),
                "Branch picker should be focused when selecting an entry"
            );

            branch_list.picker.update(cx, |picker, cx| {
                picker
                    .delegate
                    .update_matches(REMOTE_URL.to_string(), window, cx)
            })
        })
        .await;

    cx.run_until_parked();

    branch_list.update_in(cx, |branch_list, window, cx| {
        // Re-focus the picker since workspace initialization during run_until_parked
        window.focus(&branch_list.picker_focus_handle, cx);

        branch_list.picker.update(cx, |picker, cx| {
            let last_match = picker.delegate.matches.last().unwrap();
            assert!(last_match.is_new_url());
            assert!(matches!(picker.delegate.state, PickerState::NewRemote));

            picker.delegate.confirm(false, window, cx);

            assert!(
                matches!(picker.delegate.state, PickerState::CreateRemote(ref url) if url.as_ref() == REMOTE_URL),
                "State should transition to CreateRemote with the URL"
            );
        });

        assert!(
            branch_list.picker_focus_handle.is_focused(window),
            "Branch list picker should still be focused after confirming remote URL"
        );
    });

    cx.run_until_parked();

    drop(subscription);
}

#[gpui::test(iterations = 10)]
async fn test_empty_query_displays_all_branches(mut rng: StdRng, cx: &mut TestAppContext) {
    init_test(cx);
    let branch_count = rng.random_range(13..540);

    let branches: Vec<Branch> = (0..branch_count)
        .map(|i| create_test_branch(&format!("branch-{:02}", i), i == 0, None, Some(i * 100)))
        .collect();

    let (branch_list, mut ctx) = init_branch_list_test(None, branches, cx).await;
    let cx = &mut ctx;

    update_branch_list_matches_with_empty_query(&branch_list, cx).await;

    branch_list.update(cx, |branch_list, cx| {
        branch_list.picker.update(cx, |picker, _cx| {
            assert_eq!(picker.delegate.matches.len(), branch_count as usize);
        })
    });
}
