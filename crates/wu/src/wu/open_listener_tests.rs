use super::*;
use crate::wu::{open_listener::open_local_workspace, tests::init_test};
use cli::CliResponse;
use editor::Editor;
use futures::poll;
use gpui::{AppContext as _, TestAppContext, UpdateGlobal as _};
use language::LineEnding;
use remote::SshConnectionOptions;
use rope::Rope;
use serde_json::json;
use session::Session;
use std::{path::Path, sync::Arc, task::Poll};
use util::path;
use workspace::{AppState, MultiWorkspace};

struct DiscardResponseSink;

impl CliResponseSink for DiscardResponseSink {
    fn send(&self, _response: CliResponse) -> anyhow::Result<()> {
        Ok(())
    }
}

struct SyncResponseSender(std::sync::mpsc::Sender<CliResponse>);

impl CliResponseSink for SyncResponseSender {
    fn send(&self, response: CliResponse) -> anyhow::Result<()> {
        self.0
            .send(response)
            .map_err(|error| anyhow::anyhow!("{error}"))
    }
}

fn assert_ssh_parse(
    cx: &mut TestAppContext,
    input: &str,
    expected_url: Option<&str>,
    host: &str,
    username: Option<&str>,
    port: Option<u16>,
    path: &str,
) {
    if let Some(expected_url) = expected_url {
        assert_eq!(parse_ssh_url(input).unwrap().as_str(), expected_url);
    }

    let request = cx.update(|cx| {
        let rq = RawOpenRequest {
            urls: vec![input.into()],
            ..Default::default()
        };
        OpenRequest::parse(rq, cx).unwrap()
    });
    assert_eq!(
        request.remote_connection.unwrap(),
        RemoteConnectionOptions::Ssh(SshConnectionOptions {
            host: host.into(),
            username: username.map(str::to_string),
            port,
            ..Default::default()
        })
    );
    assert_eq!(request.open_paths, vec![path]);
}

#[gpui::test]
fn test_parse_ssh_urls(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);
    let cases = [
        ("ssh://me@host:/", None, "host", Some("me"), None, "/"),
        (
            "ssh://me@host:~/code",
            None,
            "host",
            Some("me"),
            None,
            "/~/code",
        ),
        (
            "ssh://me@host:22/tmp",
            None,
            "host",
            Some("me"),
            Some(22),
            "/tmp",
        ),
        (
            "ssh://user@domain.tld@host:22/tmp",
            None,
            "host",
            Some("user@domain.tld"),
            Some(22),
            "/tmp",
        ),
        (
            "ssh://domain\\user@host/dir",
            Some("ssh://domain%5Cuser@host/dir"),
            "host",
            Some("domain\\user"),
            None,
            "/dir",
        ),
        (
            r"ssh://domain\\user@localhost/project",
            Some("ssh://domain%5C%5Cuser@localhost/project"),
            "localhost",
            Some(r"domain\\user"),
            None,
            "/project",
        ),
        (
            "ssh://[2600::]:~/foo",
            Some("ssh://[2600::]/~/foo"),
            "2600::",
            None,
            None,
            "/~/foo",
        ),
        (
            "ssh://me@[2001:db8::1]:~/project",
            Some("ssh://me@[2001:db8::1]/~/project"),
            "2001:db8::1",
            Some("me"),
            None,
            "/~/project",
        ),
        (
            "ssh://me@[::1]:/tmp/file",
            Some("ssh://me@[::1]/tmp/file"),
            "::1",
            Some("me"),
            None,
            "/tmp/file",
        ),
        (
            "ssh://[2001:db8::2]:2222/tmp",
            Some("ssh://[2001:db8::2]:2222/tmp"),
            "2001:db8::2",
            None,
            Some(2222),
            "/tmp",
        ),
    ];

    for (input, expected_url, host, username, port, path) in cases {
        assert_ssh_parse(cx, input, expected_url, host, username, port, path);
    }
}

#[gpui::test]
async fn test_derive_paths_with_position_directory_with_position_like_name(
    cx: &mut TestAppContext,
) {
    let app_state = init_test(cx);
    let fs = app_state.fs.as_fake();

    // A folder whose name ends in `(N)` or `(row,col)` would otherwise be parsed as a
    // path with a row/column suffix (e.g. the MSVC-style `file.c(22)`), truncating the name.
    fs.insert_tree(
        path!("/root"),
        json!({
            "TEST (1)": {},
            "Project (2,3)": {},
            "test 123": {},
        }),
    )
    .await;

    let inputs = vec![
        path!("/root/TEST (1)").to_string(),
        path!("/root/Project (2,3)").to_string(),
        path!("/root/test 123").to_string(),
    ];
    let result = derive_paths_with_position(fs.as_ref(), inputs).await;

    let paths: Vec<_> = result
        .iter()
        .map(|p| (p.path.to_string_lossy().to_string(), p.row, p.column))
        .collect();
    assert_eq!(
        paths,
        vec![
            (path!("/root/TEST (1)").to_string(), None, None),
            (path!("/root/Project (2,3)").to_string(), None, None),
            (path!("/root/test 123").to_string(), None, None),
        ]
    );
}

// Test file with colon (`:`) in the name on non-Windows platforms,
// as it is valid for file names on Unix-like systems.
#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_derive_paths_with_position_colon_in_name_reverts_on_unix(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    let fs = app_state.fs.as_fake();

    fs.insert_tree(path!("/root"), json!({ "test.txt:10": "" }))
        .await;

    let result =
        derive_paths_with_position(fs.as_ref(), vec![path!("/root/test.txt:10").to_string()]).await;

    let paths: Vec<_> = result
        .iter()
        .map(|p| (p.path.to_string_lossy().to_string(), p.row, p.column))
        .collect();
    assert_eq!(
        paths,
        vec![(path!("/root/test.txt:10").to_string(), None, None)]
    );
}

// On Windows `:` is used to delimit NTFS alternate data streams,
// `notes.txt:10` should be parsed as `notes.txt` at row 10
#[cfg(target_os = "windows")]
#[gpui::test]
async fn test_derive_paths_with_position_colon_in_name_parsed_as_position_on_windows(
    cx: &mut TestAppContext,
) {
    let app_state = init_test(cx);
    let fs = app_state.fs.as_fake();

    fs.insert_tree(path!("/root"), json!({ "test.txt": "" }))
        .await;

    let result =
        derive_paths_with_position(fs.as_ref(), vec![path!("/root/test.txt:10").to_string()]).await;

    let paths: Vec<_> = result
        .iter()
        .map(|p| (p.path.to_string_lossy().to_string(), p.row, p.column))
        .collect();
    assert_eq!(
        paths,
        vec![(path!("/root/test.txt").to_string(), Some(10), None)]
    );
}

#[gpui::test]
fn test_parse_ssh_url_preserves_open_behavior(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    let request = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec!["ssh://me@host:/".into()],
                open_behavior: Some(cli::OpenBehavior::AlwaysNew),
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });

    assert_eq!(request.open_behavior, Some(cli::OpenBehavior::AlwaysNew));
}

#[gpui::test]
fn test_reject_ssh_urls(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    for input in [
        "ssh://me@localhost:code/vibes/mine-bot",
        "ssh://me@localhost:2222:~/project",
        "ssh://2600:::~/foo",
        "ssh://[2600::]:2222:~/foo",
    ] {
        let result = cx.update(|cx| {
            OpenRequest::parse(
                RawOpenRequest {
                    urls: vec![input.into()],
                    ..Default::default()
                },
                cx,
            )
        });
        assert!(result.is_err(), "{input} should be rejected");
    }
}

#[gpui::test]
fn test_open_options_for_behavior_always_new(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);
    let options = cx.update(|cx| {
        open_options_for_behavior(
            cli::OpenBehavior::AlwaysNew,
            &SerializedWorkspaceLocation::Local,
            cx,
        )
    });
    assert_eq!(
        options.workspace_matching,
        workspace::WorkspaceMatching::None
    );
    assert!(options.requesting_window.is_none());
}

#[gpui::test]
fn test_open_options_for_request_respects_default_open_behavior(cx: &mut TestAppContext) {
    use gpui::UpdateGlobal as _;

    let _app_state = init_test(cx);

    // A `None` behavior (e.g. a Finder or URL open) consults the UI-level
    // `default_open_behavior` setting rather than falling back to fixed
    // defaults.
    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.default_open_behavior =
                    Some(settings::DefaultOpenBehavior::NewWindow);
            });
        });
    });
    let options =
        cx.update(|cx| open_options_for_request(None, &SerializedWorkspaceLocation::Local, cx));
    assert_eq!(
        options.workspace_matching,
        workspace::WorkspaceMatching::MatchSubpaths
    );

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.default_open_behavior =
                    Some(settings::DefaultOpenBehavior::ExistingWindow);
            });
        });
    });
    let options =
        cx.update(|cx| open_options_for_request(None, &SerializedWorkspaceLocation::Local, cx));
    assert_eq!(
        options.workspace_matching,
        workspace::WorkspaceMatching::MatchExact
    );
}

#[gpui::test]
fn test_parse_focus_app_url(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    for url in ["wu://", "wu://open", "wu://open/"] {
        let request = cx.update(|cx| {
            OpenRequest::parse(
                RawOpenRequest {
                    urls: vec![url.into()],
                    ..Default::default()
                },
                cx,
            )
            .unwrap()
        });
        assert!(
            matches!(request.kind, Some(OpenRequestKind::FocusApp)),
            "expected FocusApp for {url}, got {:?}",
            request.kind
        );
        assert!(
            request.is_focus_app_only(),
            "expected is_focus_app_only for {url}"
        );
    }
}

#[gpui::test]
fn test_parse_git_commit_url(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    // Test basic git commit URL
    let request = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec!["wu://git/commit/abc123?repo=path/to/repo".into()],
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });

    match request.kind.unwrap() {
        OpenRequestKind::GitCommit { sha } => {
            assert_eq!(sha, "abc123");
        }
        _ => panic!("expected GitCommit variant"),
    }
    // Verify path was added to open_paths for workspace routing
    assert_eq!(request.open_paths, vec!["path/to/repo"]);

    // Test with URL encoded path
    let request = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec!["wu://git/commit/def456?repo=path%20with%20spaces".into()],
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });

    match request.kind.unwrap() {
        OpenRequestKind::GitCommit { sha } => {
            assert_eq!(sha, "def456");
        }
        _ => panic!("expected GitCommit variant"),
    }
    assert_eq!(request.open_paths, vec!["path with spaces"]);

    // Test with empty path
    cx.update(|cx| {
        assert!(
            OpenRequest::parse(
                RawOpenRequest {
                    urls: vec!["wu://git/commit/abc123?repo=".into()],
                    ..Default::default()
                },
                cx,
            )
            .unwrap_err()
            .to_string()
            .contains("missing repo")
        );
    });

    // Test error case: missing SHA
    let result = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec!["wu://git/commit/abc123?foo=bar".into()],
                ..Default::default()
            },
            cx,
        )
    });
    assert!(result.is_err());
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("missing repo query parameter")
    );
}

#[gpui::test]
async fn test_open_workspace_with_directory(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/root"),
            json!({
                "dir1": {
                    "file1.txt": "content1",
                    "file2.txt": "content2",
                },
            }),
        )
        .await;

    assert_eq!(cx.windows().len(), 0);

    // First open the workspace directory
    open_workspace_file(path!("/root/dir1"), <_>::default(), app_state.clone(), cx).await;

    assert_eq!(cx.windows().len(), 1);
    let multi_workspace = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                assert!(workspace.active_item_as::<Editor>(cx).is_none())
            });
        })
        .unwrap();

    // Now open a file inside that workspace
    open_workspace_file(
        path!("/root/dir1/file1.txt"),
        <_>::default(),
        app_state.clone(),
        cx,
    )
    .await;

    assert_eq!(cx.windows().len(), 1);
    multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                assert!(workspace.active_item_as::<Editor>(cx).is_some());
            });
        })
        .unwrap();

    // Opening a file inside the existing worktree with -n creates a new window.
    open_workspace_file(
        path!("/root/dir1/file1.txt"),
        workspace::OpenOptions {
            workspace_matching: workspace::WorkspaceMatching::None,
            ..Default::default()
        },
        app_state.clone(),
        cx,
    )
    .await;

    assert_eq!(cx.windows().len(), 2);
}

#[gpui::test]
async fn test_wait_with_directory_waits_for_window_close(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/root"),
            json!({
                "dir1": {
                    "file1.txt": "content1",
                },
            }),
        )
        .await;

    let response_sink = DiscardResponseSink;
    let workspace_paths = vec![path!("/root/dir1").to_owned()];

    let (done_tx, mut done_rx) = futures::channel::oneshot::channel();
    cx.spawn({
        let app_state = app_state.clone();
        move |mut cx| async move {
            let errored = open_local_workspace(
                workspace_paths,
                vec![],
                false,
                workspace::OpenOptions {
                    wait: true,
                    ..Default::default()
                },
                None,
                &response_sink,
                &app_state,
                &mut cx,
            )
            .await;
            let _ = done_tx.send(errored);
        }
    })
    .detach();

    cx.background_executor.run_until_parked();
    assert_eq!(cx.windows().len(), 1);
    assert!(matches!(poll!(&mut done_rx), Poll::Pending));

    let window = cx.windows()[0];
    cx.update_window(window, |_, window, _| window.remove_window())
        .unwrap();
    cx.background_executor.run_until_parked();

    let errored = done_rx.await.unwrap();
    assert!(!errored);
}

#[gpui::test]
async fn test_open_workspace_with_nonexistent_files(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/root"), json!({}))
        .await;

    assert_eq!(cx.windows().len(), 0);

    // Test case 1: Open a single file that does not exist yet
    open_workspace_file(
        path!("/root/file5.txt"),
        <_>::default(),
        app_state.clone(),
        cx,
    )
    .await;

    assert_eq!(cx.windows().len(), 1);
    let multi_workspace_1 = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    multi_workspace_1
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                assert!(workspace.active_item_as::<Editor>(cx).is_some())
            });
        })
        .unwrap();

    // Test case 2: Open a single file that does not exist yet,
    // but tell Zed to add it to the current workspace
    open_workspace_file(
        path!("/root/file6.txt"),
        workspace::OpenOptions {
            workspace_matching: workspace::WorkspaceMatching::MatchSubdirectory,
            ..Default::default()
        },
        app_state.clone(),
        cx,
    )
    .await;

    assert_eq!(cx.windows().len(), 1);
    multi_workspace_1
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let items = workspace.items(cx).collect::<Vec<_>>();
                assert_eq!(items.len(), 2, "Workspace should have two items");
            });
        })
        .unwrap();

    // Test case 3: Open a single file that does not exist yet,
    // but tell Zed to NOT add it to the current workspace
    open_workspace_file(
        path!("/root/file7.txt"),
        workspace::OpenOptions {
            workspace_matching: workspace::WorkspaceMatching::None,
            ..Default::default()
        },
        app_state.clone(),
        cx,
    )
    .await;

    assert_eq!(cx.windows().len(), 2);
    let multi_workspace_2 = cx.windows()[1].downcast::<MultiWorkspace>().unwrap();
    multi_workspace_2
        .update(cx, |multi_workspace, _, cx| {
            multi_workspace.workspace().update(cx, |workspace, cx| {
                let items = workspace.items(cx).collect::<Vec<_>>();
                assert_eq!(items.len(), 1, "Workspace should have two items");
            });
        })
        .unwrap();
}

async fn open_workspace_file(
    path: &str,
    open_options: workspace::OpenOptions,
    app_state: Arc<AppState>,
    cx: &TestAppContext,
) {
    let response_sink = DiscardResponseSink;

    let workspace_paths = vec![path.to_owned()];

    let errored = cx
        .spawn(|mut cx| async move {
            open_local_workspace(
                workspace_paths,
                vec![],
                false,
                open_options,
                None,
                &response_sink,
                &app_state,
                &mut cx,
            )
            .await
        })
        .await;

    assert!(!errored);
}

#[gpui::test]
async fn test_reuse_flag_functionality(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    let root_dir = if cfg!(windows) { "C:\\root" } else { "/root" };
    let file1_path = if cfg!(windows) {
        "C:\\root\\file1.txt"
    } else {
        "/root/file1.txt"
    };
    let file2_path = if cfg!(windows) {
        "C:\\root\\file2.txt"
    } else {
        "/root/file2.txt"
    };

    app_state.fs.create_dir(Path::new(root_dir)).await.unwrap();
    app_state
        .fs
        .create_file(Path::new(file1_path), Default::default())
        .await
        .unwrap();
    app_state
        .fs
        .save(
            Path::new(file1_path),
            &Rope::from("content1"),
            LineEnding::Unix,
        )
        .await
        .unwrap();
    app_state
        .fs
        .create_file(Path::new(file2_path), Default::default())
        .await
        .unwrap();
    app_state
        .fs
        .save(
            Path::new(file2_path),
            &Rope::from("content2"),
            LineEnding::Unix,
        )
        .await
        .unwrap();

    // First, open a workspace normally
    let response_sink = DiscardResponseSink;
    let workspace_paths = vec![file1_path.to_string()];

    let _errored = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                open_local_workspace(
                    workspace_paths,
                    vec![],
                    false,
                    workspace::OpenOptions::default(),
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    // Now test the reuse functionality - should replace the existing workspace
    let workspace_paths_reuse = vec![file1_path.to_string()];
    let paths: Vec<PathBuf> = workspace_paths_reuse.iter().map(PathBuf::from).collect();
    let window_to_replace = workspace::find_existing_workspace(
        &paths,
        &workspace::OpenOptions::default(),
        &workspace::SerializedWorkspaceLocation::Local,
        &mut cx.to_async(),
    )
    .await
    .0
    .unwrap()
    .0;

    let errored_reuse = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                let response_sink = DiscardResponseSink;
                open_local_workspace(
                    workspace_paths_reuse,
                    vec![],
                    false,
                    workspace::OpenOptions {
                        requesting_window: Some(window_to_replace),
                        ..Default::default()
                    },
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    assert!(!errored_reuse);
}

#[gpui::test]
fn test_parse_git_clone_url(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    let request = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec!["wu://git/clone/?repo=https://github.com/zed-industries/zed.git".into()],
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });

    match request.kind {
        Some(OpenRequestKind::GitClone { repo_url }) => {
            assert_eq!(repo_url, "https://github.com/zed-industries/zed.git");
        }
        _ => panic!("Expected GitClone kind"),
    }
}

#[gpui::test]
fn test_parse_git_clone_url_without_slash(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    let request = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec!["wu://git/clone?repo=https://github.com/zed-industries/zed.git".into()],
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });

    match request.kind {
        Some(OpenRequestKind::GitClone { repo_url }) => {
            assert_eq!(repo_url, "https://github.com/zed-industries/zed.git");
        }
        _ => panic!("Expected GitClone kind"),
    }
}

#[gpui::test]
fn test_parse_git_clone_url_with_encoding(cx: &mut TestAppContext) {
    let _app_state = init_test(cx);

    let request = cx.update(|cx| {
        OpenRequest::parse(
            RawOpenRequest {
                urls: vec![
                    "wu://git/clone/?repo=https%3A%2F%2Fgithub.com%2Fzed-industries%2Fzed.git"
                        .into(),
                ],
                ..Default::default()
            },
            cx,
        )
        .unwrap()
    });

    match request.kind {
        Some(OpenRequestKind::GitClone { repo_url }) => {
            assert_eq!(repo_url, "https://github.com/zed-industries/zed.git");
        }
        _ => panic!("Expected GitClone kind"),
    }
}

#[gpui::test]
async fn test_add_flag_prefers_focused_window(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    let root_dir = if cfg!(windows) { "C:\\root" } else { "/root" };
    let file1_path = if cfg!(windows) {
        "C:\\root\\file1.txt"
    } else {
        "/root/file1.txt"
    };
    let file2_path = if cfg!(windows) {
        "C:\\root\\file2.txt"
    } else {
        "/root/file2.txt"
    };

    app_state.fs.create_dir(Path::new(root_dir)).await.unwrap();
    app_state
        .fs
        .create_file(Path::new(file1_path), Default::default())
        .await
        .unwrap();
    app_state
        .fs
        .save(
            Path::new(file1_path),
            &Rope::from("content1"),
            LineEnding::Unix,
        )
        .await
        .unwrap();
    app_state
        .fs
        .create_file(Path::new(file2_path), Default::default())
        .await
        .unwrap();
    app_state
        .fs
        .save(
            Path::new(file2_path),
            &Rope::from("content2"),
            LineEnding::Unix,
        )
        .await
        .unwrap();

    // Open first workspace
    let workspace_paths_1 = vec![file1_path.to_string()];
    let _errored = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                let response_sink = DiscardResponseSink;
                open_local_workspace(
                    workspace_paths_1,
                    Vec::new(),
                    false,
                    workspace::OpenOptions::default(),
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    assert_eq!(cx.windows().len(), 1);
    let multi_workspace_1 = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();

    // Open second workspace in a new window
    let workspace_paths_2 = vec![file2_path.to_string()];
    let _errored = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                let response_sink = DiscardResponseSink;
                open_local_workspace(
                    workspace_paths_2,
                    Vec::new(),
                    false,
                    workspace::OpenOptions {
                        workspace_matching: workspace::WorkspaceMatching::None, // Force new window
                        ..Default::default()
                    },
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    assert_eq!(cx.windows().len(), 2);
    let multi_workspace_2 = cx.windows()[1].downcast::<MultiWorkspace>().unwrap();

    // Focus window2
    multi_workspace_2
        .update(cx, |_, window, _| {
            window.activate_window();
        })
        .unwrap();

    // Now use --add flag (open_behavior = OpenBehavior::Add) to add a new file
    // It should open in the focused window (window2), not an arbitrary window
    let new_file_path = if cfg!(windows) {
        "C:\\root\\new_file.txt"
    } else {
        "/root/new_file.txt"
    };
    app_state
        .fs
        .create_file(Path::new(new_file_path), Default::default())
        .await
        .unwrap();

    let workspace_paths_add = vec![new_file_path.to_string()];
    let _errored = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                let response_sink = DiscardResponseSink;
                open_local_workspace(
                    workspace_paths_add,
                    Vec::new(),
                    false,
                    workspace::OpenOptions {
                        workspace_matching: workspace::WorkspaceMatching::MatchSubdirectory, // --add flag
                        ..Default::default()
                    },
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    // Should still have 2 windows (file added to existing focused window)
    assert_eq!(cx.windows().len(), 2);

    // Verify the file was added to window2 (the focused one)
    multi_workspace_2
        .update(cx, |workspace, _, cx| {
            let items = workspace.workspace().read(cx).items(cx).collect::<Vec<_>>();
            // Should have 2 items now (file2.txt and new_file.txt)
            assert_eq!(items.len(), 2, "Focused window should have 2 items");
        })
        .unwrap();

    // Verify window1 still has only 1 item
    multi_workspace_1
        .update(cx, |workspace, _, cx| {
            let items = workspace.workspace().read(cx).items(cx).collect::<Vec<_>>();
            assert_eq!(items.len(), 1, "Other window should still have 1 item");
        })
        .unwrap();
}

#[gpui::test]
async fn test_dev_container_flag_opens_modal(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    cx.update(|cx| recent_projects::init(cx));

    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/project"),
            json!({
                ".devcontainer": {
                    "devcontainer.json": "{}"
                },
                "src": {
                    "main.rs": "fn main() {}"
                }
            }),
        )
        .await;

    let errored = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                let response_sink = DiscardResponseSink;
                open_local_workspace(
                    vec![path!("/project").to_owned()],
                    vec![],
                    false,
                    workspace::OpenOptions {
                        open_in_dev_container: true,
                        ..Default::default()
                    },
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    assert!(!errored);
    cx.run_until_parked();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            let flag = multi_workspace.workspace().read(cx).open_in_dev_container();
            assert!(
                !flag,
                "open_in_dev_container flag should be consumed by suggest_on_worktree_updated"
            );
        })
        .unwrap();
}

#[gpui::test]
async fn test_dev_container_flag_cleared_without_config(cx: &mut TestAppContext) {
    let app_state = init_test(cx);
    cx.update(|cx| recent_projects::init(cx));

    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/project"),
            json!({
                "src": {
                    "main.rs": "fn main() {}"
                }
            }),
        )
        .await;

    let errored = cx
        .spawn({
            let app_state = app_state.clone();
            |mut cx| async move {
                let response_sink = DiscardResponseSink;
                open_local_workspace(
                    vec![path!("/project").to_owned()],
                    vec![],
                    false,
                    workspace::OpenOptions {
                        open_in_dev_container: true,
                        ..Default::default()
                    },
                    None,
                    &response_sink,
                    &app_state,
                    &mut cx,
                )
                .await
            }
        })
        .await;

    assert!(!errored);

    cx.run_until_parked();

    let multi_workspace = cx.update(|cx| cx.windows()[0].downcast::<MultiWorkspace>().unwrap());
    multi_workspace
        .update(cx, |multi_workspace, _, cx| {
            let flag = multi_workspace.workspace().read(cx).open_in_dev_container();
            assert!(
                !flag,
                "open_in_dev_container flag should be cleared when no devcontainer config exists"
            );
        })
        .unwrap();
}

fn make_cli_open_request(paths: Vec<String>, open_behavior: cli::OpenBehavior) -> CliRequest {
    CliRequest::Open {
        paths,
        urls: vec![],
        diff_paths: vec![],
        diff_all: false,
        wsl: None,
        wait: false,
        open_behavior,
        env: None,
        user_data_dir: None,
        dev_container: false,
        cwd: None,
    }
}

fn make_cli_url_open_request(urls: Vec<String>, open_behavior: cli::OpenBehavior) -> CliRequest {
    CliRequest::Open {
        paths: vec![],
        urls,
        diff_paths: vec![],
        diff_all: false,
        wsl: None,
        wait: false,
        open_behavior,
        env: None,
        user_data_dir: None,
        dev_container: false,
        cwd: None,
    }
}

/// Runs the real [`cli::run_cli_response_loop`] on an OS thread against
/// the Zed-side `handle_cli_connection` on the GPUI foreground executor,
/// using `allow_parking` so the test scheduler tolerates cross-thread
/// wakeups.
///
/// Returns `(exit_status, prompt_was_shown)`.
fn run_cli_with_zed_handler(
    cx: &mut TestAppContext,
    app_state: Arc<AppState>,
    open_request: CliRequest,
    prompt_response: Option<cli::CliBehaviorSetting>,
) -> (i32, bool) {
    cx.executor().allow_parking();

    let (request_tx, request_rx) = mpsc::unbounded::<CliRequest>();
    let (response_tx, response_rx) = std::sync::mpsc::channel::<CliResponse>();
    let response_sink: Box<dyn CliResponseSink> = Box::new(SyncResponseSender(response_tx));

    cx.spawn(|mut cx| async move {
        handle_cli_connection((request_rx, response_sink), app_state, &mut cx).await;
    })
    .detach();

    let prompt_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let prompt_called_for_thread = prompt_called.clone();

    let cli_thread = std::thread::spawn(move || -> anyhow::Result<i32> {
        request_tx
            .unbounded_send(open_request)
            .map_err(|error| anyhow::anyhow!("{error}"))?;

        while let Ok(response) = response_rx.recv() {
            match response {
                CliResponse::Ping => {}
                CliResponse::Stdout { .. } | CliResponse::Stderr { .. } => {}
                CliResponse::Exit { status } => return Ok(status),
                CliResponse::PromptOpenBehavior => {
                    prompt_called_for_thread.store(true, std::sync::atomic::Ordering::SeqCst);
                    let behavior =
                        prompt_response.unwrap_or(cli::CliBehaviorSetting::ExistingWindow);
                    request_tx
                        .unbounded_send(CliRequest::SetOpenBehavior {
                            behavior,
                            persist: prompt_response.is_some(),
                        })
                        .map_err(|error| anyhow::anyhow!("{error}"))?;
                }
            }
        }

        anyhow::bail!("CLI response channel closed without Exit")
    });

    while !cli_thread.is_finished() {
        cx.run_until_parked();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }

    let exit_status = cli_thread.join().unwrap().expect("CLI loop failed");
    let prompt_shown = prompt_called.load(std::sync::atomic::Ordering::SeqCst);

    // Flush any remaining async work (e.g. settings file writes).
    cx.run_until_parked();

    (exit_status, prompt_shown)
}

#[gpui::test]
async fn test_e2e_no_flags_no_windows_no_prompt(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project"), json!({ "file.txt": "content" }))
        .await;

    assert_eq!(cx.windows().len(), 0);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project/file.txt").to_string()],
            cli::OpenBehavior::Default,
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when no windows exist"
    );
    assert_eq!(cx.windows().len(), 1);
}

#[gpui::test]
async fn test_e2e_prompt_user_picks_new_window(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project_a"), json!({ "file.txt": "content" }))
        .await;
    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project_b"), json!({ "file.txt": "content" }))
        .await;

    // Create an existing window with project_a
    open_workspace_file(
        path!("/project_a"),
        Default::default(),
        app_state.clone(),
        cx,
    )
    .await;
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state.clone(),
        make_cli_open_request(
            vec![path!("/project_b").to_string()],
            cli::OpenBehavior::Default,
        ),
        Some(cli::CliBehaviorSetting::NewWindow),
    );

    assert_eq!(status, 0);
    assert!(prompt_shown, "prompt should be shown");
    assert_eq!(cx.windows().len(), 2);

    let settings_text = app_state
        .fs
        .load(paths::settings_file())
        .await
        .unwrap_or_default();
    assert!(
        settings_text.contains("new_window"),
        "settings should contain 'new_window', got: {settings_text}"
    );
}

#[gpui::test]
async fn test_e2e_setting_already_configured_no_prompt(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project"), json!({ "file.txt": "content" }))
        .await;

    // Pre-configure the setting in settings.json
    app_state
        .fs
        .as_fake()
        .insert_tree(
            paths::config_dir(),
            json!({
                "settings.json": r#"{"cli_default_open_behavior": "existing_window"}"#
            }),
        )
        .await;

    // Create an existing window
    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project/file.txt").to_string()],
            cli::OpenBehavior::Default,
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when setting already configured"
    );
}

#[gpui::test]
async fn test_e2e_new_window_setting_restores_workspace_when_no_paths(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project"), json!({ "file.txt": "content" }))
        .await;

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.cli_default_open_behavior =
                    Some(settings::CliDefaultOpenBehavior::NewWindow);
            });
        });
    });

    let session_id = cx.read(|cx| app_state.session.read(cx).id().to_owned());

    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    let multi_workspace = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    let serialization_tasks = multi_workspace
        .update(cx, |multi_workspace, window, cx| {
            multi_workspace.flush_all_serialization(window, cx)
        })
        .unwrap();
    futures::future::join_all(serialization_tasks).await;

    multi_workspace
        .update(cx, |_, window, _| window.remove_window())
        .unwrap();
    cx.run_until_parked();
    assert_eq!(cx.windows().len(), 0);

    cx.update(|cx| {
        app_state.session.update(cx, |app_session, _cx| {
            app_session.replace_session_for_test(Session::test_with_old_session(session_id));
        });
    });

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(Vec::new(), cli::OpenBehavior::Default),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when no windows exist"
    );
    assert_eq!(cx.windows().len(), 1);

    let restored_window = cx.windows()[0].downcast::<MultiWorkspace>().unwrap();
    restored_window
        .read_with(cx, |multi_workspace, cx| {
            let root_paths = multi_workspace.workspace().read(cx).root_paths(cx);
            assert!(
                root_paths
                    .iter()
                    .any(|path| path.as_ref() == Path::new(path!("/project"))),
                "expected CLI launch with no paths to restore /project, got {root_paths:?}"
            );
        })
        .unwrap();
}

#[gpui::test]
async fn test_e2e_new_window_setting_opens_project_root_in_new_window(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project"), json!({ "file.txt": "content" }))
        .await;

    app_state
        .fs
        .as_fake()
        .insert_tree(
            paths::config_dir(),
            json!({
                "settings.json": r#"{"cli_default_open_behavior": "new_window"}"#
            }),
        )
        .await;

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.cli_default_open_behavior =
                    Some(settings::CliDefaultOpenBehavior::NewWindow);
            });
        });
    });

    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project").to_string()],
            cli::OpenBehavior::Default,
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when setting already configured"
    );
    assert_eq!(cx.windows().len(), 2);
}

#[gpui::test]
async fn test_e2e_new_window_setting_focuses_existing_window_for_subpaths(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/project"),
            json!({
                "file.txt": "content",
                "src": {
                    "main.rs": "fn main() {}",
                },
            }),
        )
        .await;

    app_state
        .fs
        .as_fake()
        .insert_tree(
            paths::config_dir(),
            json!({
                "settings.json": r#"{"cli_default_open_behavior": "new_window"}"#
            }),
        )
        .await;

    cx.update(|cx| {
        settings::SettingsStore::update_global(cx, |store, cx| {
            store.update_user_settings(cx, |settings| {
                settings.workspace.cli_default_open_behavior =
                    Some(settings::CliDefaultOpenBehavior::NewWindow);
            });
        });
    });

    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state.clone(),
        make_cli_open_request(
            vec![path!("/project/src").to_string()],
            cli::OpenBehavior::Default,
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when setting already configured"
    );
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project/file.txt").to_string()],
            cli::OpenBehavior::Default,
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when setting already configured"
    );
    assert_eq!(cx.windows().len(), 1);
}

#[gpui::test]
async fn test_e2e_explicit_existing_flag_no_prompt(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project"), json!({ "file.txt": "content" }))
        .await;

    // Create an existing window
    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project/file.txt").to_string()],
            cli::OpenBehavior::ExistingWindow, // -e flag: force existing window
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(!prompt_shown, "no prompt should be shown with -e flag");
    assert_eq!(cx.windows().len(), 1);
}

#[gpui::test]
async fn test_e2e_explicit_new_flag_no_prompt(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project_a"), json!({ "file.txt": "content" }))
        .await;
    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project_b"), json!({ "file.txt": "content" }))
        .await;

    // Create an existing window
    open_workspace_file(
        path!("/project_a"),
        Default::default(),
        app_state.clone(),
        cx,
    )
    .await;
    assert_eq!(cx.windows().len(), 1);

    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project_b/file.txt").to_string()],
            cli::OpenBehavior::AlwaysNew, // -n flag: force new window
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(!prompt_shown, "no prompt should be shown with -n flag");
    assert_eq!(cx.windows().len(), 2);
}

#[gpui::test]
async fn test_e2e_explicit_new_flag_with_file_url_opens_new_window(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(path!("/project"), json!({ "file.txt": "content" }))
        .await;

    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    let file_url = format!(
        "file://{}",
        urlencoding::encode(path!("/project/file.txt")).into_owned()
    );
    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_url_open_request(vec![file_url], cli::OpenBehavior::AlwaysNew),
        None,
    );

    assert_eq!(status, 0);
    assert!(!prompt_shown, "no prompt should be shown with -n flag");
    assert_eq!(cx.windows().len(), 2);
}

#[gpui::test]
async fn test_e2e_paths_in_existing_workspace_no_prompt(cx: &mut TestAppContext) {
    let app_state = init_test(cx);

    app_state
        .fs
        .as_fake()
        .insert_tree(
            path!("/project"),
            json!({
                "src": {
                    "main.rs": "fn main() {}",
                }
            }),
        )
        .await;

    // Open the project directory as a workspace
    open_workspace_file(path!("/project"), Default::default(), app_state.clone(), cx).await;
    assert_eq!(cx.windows().len(), 1);

    // Opening a file inside the already-open workspace should not prompt
    let (status, prompt_shown) = run_cli_with_zed_handler(
        cx,
        app_state,
        make_cli_open_request(
            vec![path!("/project/src/main.rs").to_string()],
            cli::OpenBehavior::Default,
        ),
        None,
    );

    assert_eq!(status, 0);
    assert!(
        !prompt_shown,
        "no prompt should be shown when paths are in an existing workspace"
    );
    // File opened in existing window
    assert_eq!(cx.windows().len(), 1);
}
