use crate::{
    AgentChatSettings, AgentKind, ChatView, NewWorktreeChat,
    agent_panel::{agent_chat_enabled, chat_roots, new_chat_kind, open_chat, store_for},
    git_cli::{Git, git_binary},
    model_picker::{agent_icon_name, brand_tint},
    session::{AgentSession, AgentStore},
};
use anyhow::{Context as _, Result, bail, ensure};
use collections::HashSet;
use git_ui_core::worktree_service::create_worktree_workspace;
use gpui::{
    App, AppContext as _, AsyncApp, Context, Entity, PromptButton, PromptLevel, SharedString,
    TaskExt as _, WeakEntity, Window, WindowHandle,
};
use i18n::t;
use serde::{Deserialize, Serialize};
use settings::Settings as _;
use std::{
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use ui::{ContextMenu, ContextMenuEntry, prelude::*};
use util::ResultExt as _;
use workspace::{MultiWorkspace, RemovalIntent, Toast, Workspace, notifications::NotificationId};
use wu_actions::{CreateWorktree, NewWorktreeBranchTarget};

struct WorktreeToast;

const SUBMODULE_MODE: &str = "160000";
const MAX_LISTED_FILES: usize = 5;
const REMOVAL_ATTEMPTS: usize = 4;
const REMOVAL_RETRY_DELAY: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatWorktree {
    pub path: PathBuf,
    pub branch: String,
    pub base_path: PathBuf,
    pub base_branch: String,
}

pub(crate) fn init(cx: &mut App) {
    cx.observe_new(|workspace: &mut Workspace, _, _| {
        workspace.register_action(|workspace, _: &NewWorktreeChat, window, cx| {
            if !agent_chat_enabled(cx) {
                return;
            }
            let roots = chat_roots(workspace.project(), cx);
            let store = store_for(workspace, cx);
            if let Some(kind) = new_chat_kind(&store, &roots, cx) {
                new_worktree_chat(workspace, kind, window, cx);
            }
        });
    })
    .detach();
}

fn show_message(
    workspace: &mut Workspace,
    message: impl Into<String>,
    cx: &mut Context<Workspace>,
) {
    workspace.show_toast(
        Toast::new(NotificationId::unique::<WorktreeToast>(), message.into()),
        cx,
    );
}

pub(crate) fn worktree_submenu(menu: ContextMenu, workspace: WeakEntity<Workspace>) -> ContextMenu {
    menu.submenu(t!("New Chat in Worktree"), move |menu, _, cx| {
        let agents = AgentChatSettings::get_global(cx).agents().to_vec();
        agents.into_iter().fold(menu, |menu, kind| {
            let workspace = workspace.clone();
            menu.item(
                ContextMenuEntry::new(kind.label())
                    .icon(agent_icon_name(kind))
                    .when_some(brand_tint(kind), |entry, tint| {
                        entry.icon_color(Color::Custom(tint))
                    })
                    .handler(move |window, cx| {
                        workspace
                            .update(cx, |workspace, cx| {
                                new_worktree_chat(workspace, kind, window, cx)
                            })
                            .log_err();
                    }),
            )
        })
    })
}

pub(crate) fn new_worktree_chat(
    workspace: &mut Workspace,
    kind: AgentKind,
    window: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let project = workspace.project().clone();
    if project.read(cx).is_via_remote_server() {
        show_message(
            workspace,
            t!("Agent chats only work in local projects for now.").to_string(),
            cx,
        );
        return;
    }
    let roots = chat_roots(&project, cx);
    let [root] = roots.as_slice() else {
        show_message(
            workspace,
            t!("Worktree chats only work in projects with one folder.").to_string(),
            cx,
        );
        return;
    };
    let repository = project
        .read(cx)
        .repositories(cx)
        .values()
        .filter(|repository| root.starts_with(&repository.read(cx).work_directory_abs_path))
        .max_by_key(|repository| {
            repository
                .read(cx)
                .work_directory_abs_path
                .components()
                .count()
        })
        .cloned();
    let Some(repository) = repository else {
        show_message(
            workspace,
            t!("Worktree chats need a project with a Git repository.").to_string(),
            cx,
        );
        return;
    };
    let repository = repository.read(cx);
    let base_path = repository.work_directory_abs_path.to_path_buf();
    let folder = root
        .strip_prefix(&base_path)
        .unwrap_or(Path::new(""))
        .to_path_buf();
    let Some(base_branch) = repository
        .branch
        .as_ref()
        .map(|branch| branch.name().to_string())
    else {
        show_message(
            workspace,
            t!("Switch to a branch first, so the chat's work has somewhere to go back to.")
                .to_string(),
            cx,
        );
        return;
    };
    let has_changes = repository.status().next().is_some();
    let Some(window_handle) = window.window_handle().downcast::<MultiWorkspace>() else {
        return;
    };
    let creating = create_worktree_workspace(
        workspace,
        &CreateWorktree {
            worktree_name: None,
            branch_target: NewWorktreeBranchTarget::CurrentBranch,
        },
        window,
        None,
        cx,
    );
    let git_binary = git_binary(cx);
    cx.spawn_in(window, async move |this, cx| {
        // The worktree service already showed what went wrong.
        let created = creating.await?.workspace;
        let path = created.read_with(cx, |created, cx| {
            chat_roots(created.project(), cx).into_iter().next()
        });
        let path = path.context("the new worktree has no folder")?;
        let branch = {
            let git = Git::new(git_binary, path.clone());
            cx.background_spawn(async move { start_branch(&git).await })
                .await
        };
        let branch = match branch {
            Ok(branch) => branch,
            Err(error) => {
                this.update(cx, |workspace, cx| {
                    show_message(
                        workspace,
                        t!(
                            "Couldn't make a branch for the worktree: {error}",
                            error = format!("{error:#}")
                        )
                        .to_string(),
                        cx,
                    )
                })?;
                return Ok(());
            }
        };
        let worktree = ChatWorktree {
            path,
            branch,
            base_path,
            base_branch,
        };
        window_handle.update(cx, |multi, window, cx| {
            multi.activate(created.clone(), None, window, cx);
            created.update(cx, |workspace, cx| {
                let store = store_for(workspace, cx);
                let session = store.update(cx, |store, cx| {
                    store.create_worktree_session(kind, &folder, worktree, cx)
                });
                open_chat(workspace, session, window, cx);
                if has_changes {
                    show_message(
                        workspace,
                        t!(
                            "This worktree starts from the last commit. Your uncommitted changes stay in the original folder."
                        )
                        .to_string(),
                        cx,
                    );
                }
            });
        })?;
        anyhow::Ok(())
    })
    .detach_and_log_err(cx);
}

async fn start_branch(git: &Git) -> Result<String> {
    let name = git
        .directory()
        .parent()
        .and_then(|parent| parent.file_name())
        .and_then(|name| name.to_str())
        .context("the worktree has no name")?
        .to_string();
    let taken = git
        .run(&["for-each-ref", "--format=%(refname:short)", "refs/heads"])
        .await?;
    let branch = std::iter::once(name.clone())
        .chain((2..).map(|number| format!("{name}-{number}")))
        .find(|branch| !taken.lines().any(|taken| taken == branch))
        .context("no free branch name")?;
    git.run(&["switch", "--quiet", "--create", &branch]).await?;
    Ok(branch)
}

#[derive(Debug, PartialEq, Eq)]
struct WorktreeState {
    uncommitted: usize,
    /// `None` when the original branch is gone, so there is nothing to compare with.
    unmerged: Option<usize>,
    ignored: Vec<String>,
}

struct WorktreeGit {
    worktree: ChatWorktree,
    in_worktree: Git,
    in_base: Git,
}

#[derive(Debug, PartialEq, Eq)]
enum Merge {
    Done,
    Conflicts,
}

impl WorktreeGit {
    fn new(worktree: ChatWorktree, git_binary: PathBuf) -> Self {
        Self {
            in_worktree: Git::new(git_binary.clone(), worktree.path.clone()),
            in_base: Git::new(git_binary, worktree.base_path.clone()),
            worktree,
        }
    }

    async fn state(&self) -> Result<WorktreeState> {
        if !self.worktree.path.exists() {
            return Ok(WorktreeState {
                uncommitted: 0,
                unmerged: self.unmerged_commits(&self.in_base, None).await?,
                ignored: Vec::new(),
            });
        }
        let status = self
            .in_worktree
            .run(&[
                "status",
                "--porcelain",
                "--untracked-files=all",
                "--ignored=matching",
            ])
            .await?;
        let (ignored, uncommitted): (Vec<&str>, Vec<&str>) = status
            .lines()
            .filter(|line| !line.is_empty())
            .partition(|line| line.starts_with("!! "));
        Ok(WorktreeState {
            uncommitted: uncommitted.len(),
            unmerged: self
                .unmerged_commits(&self.in_worktree, Some("HEAD"))
                .await?,
            ignored: ignored
                .into_iter()
                .map(|line| line.trim_start_matches("!! ").to_string())
                .collect(),
        })
    }

    async fn unmerged_commits(&self, git: &Git, head: Option<&str>) -> Result<Option<usize>> {
        let base = format!("refs/heads/{}", self.worktree.base_branch);
        let branch = self.branch_ref();
        let mut tips: Vec<&str> = head.into_iter().collect();
        if self.has_ref(&branch).await? {
            tips.push(&branch);
        }
        if tips.is_empty() {
            return Ok(Some(0));
        }
        if !self.has_ref(&base).await? {
            return Ok(None);
        }
        let mut args = vec!["rev-list", "--count"];
        args.extend(tips);
        args.extend(["--not", &base]);
        Ok(Some(git.run(&args).await?.parse()?))
    }

    fn branch_ref(&self) -> String {
        format!("refs/heads/{}", self.worktree.branch)
    }

    async fn has_ref(&self, name: &str) -> Result<bool> {
        let output = self
            .in_base
            .output(&["rev-parse", "--quiet", "--verify", name], None)
            .await?;
        Ok(output.status.success())
    }

    /// Committing now would put conflict markers or half a rebase into the original branch.
    async fn is_unfinished(&self) -> Result<bool> {
        let unmerged = self.in_worktree.run(&["ls-files", "--unmerged"]).await?;
        if !unmerged.is_empty() {
            return Ok(true);
        }
        for name in [
            "rebase-merge",
            "rebase-apply",
            "CHERRY_PICK_HEAD",
            "REVERT_HEAD",
        ] {
            let path = self
                .in_worktree
                .run(&["rev-parse", "--git-path", name])
                .await?;
            if self.worktree.path.join(path).exists() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Git only records a link to a repository inside the worktree, so its files go away with the worktree.
    async fn inner_repository_at_risk(&self) -> Result<Option<String>> {
        let untracked = self
            .in_worktree
            .run(&["ls-files", "--others", "--exclude-standard", "-z"])
            .await?;
        if let Some(repository) = untracked.split('\0').find(|path| path.ends_with('/')) {
            return Ok(Some(repository.trim_end_matches('/').to_string()));
        }
        let base = format!("refs/heads/{}", self.worktree.base_branch);
        let common = self.in_worktree.run(&["merge-base", "HEAD", &base]).await?;
        let changed = self
            .in_worktree
            .run(&[
                "diff",
                "--raw",
                "-z",
                "--no-renames",
                "--ignore-submodules=none",
                &common,
            ])
            .await?;
        let mut fields = changed.split('\0');
        while let (Some(change), Some(path)) = (fields.next(), fields.next()) {
            if change.split(' ').nth(1) != Some(SUBMODULE_MODE) {
                continue;
            }
            let folder = self.worktree.path.join(path);
            if folder.join(".git").exists() && !self.is_pushed_submodule(path, &folder).await? {
                return Ok(Some(path.to_string()));
            }
        }
        Ok(None)
    }

    async fn is_pushed_submodule(&self, path: &str, folder: &Path) -> Result<bool> {
        let registered = self
            .in_worktree
            .output(&["submodule", "status", "--", path], None)
            .await?;
        if !registered.status.success() {
            return Ok(false);
        }
        let inside = self.in_worktree.in_directory(folder);
        let changes = inside.run(&["status", "--porcelain"]).await?;
        let unpushed = inside
            .run(&["rev-list", "--count", "HEAD", "--not", "--remotes"])
            .await?;
        Ok(changes.is_empty() && unpushed == "0")
    }

    async fn commit_everything(&self, message: &str) -> Result<()> {
        ensure!(
            !self.is_unfinished().await?,
            "{}",
            t!(
                "The worktree has unresolved conflicts or an unfinished rebase. Let the agent finish it first."
            )
        );
        if let Some(path) = self.inner_repository_at_risk().await? {
            bail!(
                "{}",
                t!(
                    "{path} is a Git repository of its own, so merging would lose its work. Push it or move it out of the worktree first.",
                    path = path
                )
            );
        }
        if self.state().await?.uncommitted > 0 {
            self.in_worktree.run(&["add", "--all"]).await?;
            self.in_worktree
                // The default cleanup drops a title that starts with `#`.
                .run(&["commit", "--quiet", "--cleanup=whitespace", "-m", message])
                .await?;
        }
        Ok(())
    }

    async fn ensure_merged(&self) -> Result<()> {
        let state = self.state().await?;
        ensure!(
            state.uncommitted == 0 && state.unmerged == Some(0),
            "{}",
            t!("The worktree changed while it was merged.")
        );
        Ok(())
    }

    async fn merge(&self, message: &str) -> Result<Merge> {
        let base = &self.worktree.base_path;
        let current = self.in_base.run(&["branch", "--show-current"]).await?;
        ensure!(
            current == self.worktree.base_branch,
            "{}",
            t!(
                "{folder} is no longer on {branch}. Switch it back first.",
                folder = base.display(),
                branch = self.worktree.base_branch
            )
        );
        ensure!(
            !self.has_ref("MERGE_HEAD").await?,
            "{}",
            t!(
                "Finish the merge in {folder} first.",
                folder = base.display()
            )
        );
        let head = if self.worktree.path.exists() {
            self.commit_everything(message).await?;
            // The agent may have switched branches or detached HEAD.
            self.in_worktree.run(&["rev-parse", "HEAD"]).await?
        } else {
            self.in_base.run(&["rev-parse", &self.branch_ref()]).await?
        };
        let merged = self
            .in_base
            .run(&[
                "merge",
                "--no-edit",
                // A conflict with an autostash would count as a success.
                "--no-autostash",
                "--commit",
                "--no-squash",
                "-m",
                &format!("Merge branch '{}'", self.worktree.branch),
                &head,
            ])
            .await;
        let Err(error) = merged else {
            self.ensure_merged().await?;
            return Ok(Merge::Done);
        };
        if self.has_ref("MERGE_HEAD").await? {
            let conflicts = self.in_base.run(&["ls-files", "--unmerged"]).await?;
            self.in_base.run(&["merge", "--abort"]).await?;
            if !conflicts.is_empty() {
                return Ok(Merge::Conflicts);
            }
        }
        Err(error)
    }

    async fn remove(&self, discard: bool) -> Result<()> {
        let path = &self.worktree.path;
        if !discard {
            self.ensure_merged().await?;
        }
        if path.exists() {
            // Plain removal refuses worktrees with submodules, even unchanged ones.
            self.in_base
                .run(&[
                    "worktree".as_ref(),
                    "remove".as_ref(),
                    "--force".as_ref(),
                    path.as_os_str(),
                ])
                .await?;
        } else {
            self.in_base.run(&["worktree", "prune"]).await?;
        }
        if let Some(parent) = path.parent() {
            std::fs::remove_dir(parent).ok();
        }
        let branch = &self.worktree.branch;
        if self.has_ref(&self.branch_ref()).await? {
            // `-d` also compares with the remote branch, which can be behind.
            self.in_base
                .run(&["branch", "--quiet", "-D", branch])
                .await?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Finish {
    Merge,
    Delete,
}

fn files_and_commits(state: &WorktreeState) -> String {
    let files = match state.uncommitted {
        0 => None,
        1 => Some(t!("1 uncommitted file").to_string()),
        count => Some(t!("{count} uncommitted files", count = count).to_string()),
    };
    let commits = match state.unmerged {
        Some(0) => None,
        Some(1) => Some(t!("1 commit").to_string()),
        None => Some(t!("all commits").to_string()),
        Some(count) => Some(t!("{count} commits", count = count).to_string()),
    };
    files
        .into_iter()
        .chain(commits)
        .collect::<Vec<_>>()
        .join(", ")
}

fn question(
    finish: Finish,
    worktree: &ChatWorktree,
    state: Option<&WorktreeState>,
    unsaved: usize,
) -> (SharedString, SharedString, SharedString) {
    let work = match state {
        Some(state) => files_and_commits(state),
        None => t!("Changes").to_string(),
    };
    let (title, mut detail, button) = match finish {
        Finish::Merge => (
            t!(
                "Merge \"{branch}\" into \"{base}\"?",
                branch = worktree.branch,
                base = worktree.base_branch
            ),
            if work.is_empty() {
                t!("There is nothing new to merge. The worktree is deleted.")
            } else {
                t!(
                    "This merges {work}. Uncommitted files are committed first, and the worktree is deleted afterwards.",
                    work = work
                )
            },
            t!("Merge"),
        ),
        Finish::Delete => (
            t!("Delete worktree \"{branch}\"?", branch = worktree.branch),
            if work.is_empty() {
                t!(
                    "Everything in it is already in \"{base}\".",
                    base = worktree.base_branch
                )
            } else {
                t!(
                    "{work} that are not in \"{base}\" will be lost. This can't be undone.",
                    work = work,
                    base = worktree.base_branch
                )
            },
            t!("Delete"),
        ),
    };
    if unsaved > 0 {
        let warning = match unsaved {
            1 => t!("1 file has unsaved changes, which are lost too."),
            count => t!(
                "{count} files have unsaved changes, which are lost too.",
                count = count
            ),
        };
        detail = format!("{detail}\n\n{warning}").into();
    }
    if let Some(state) = state.filter(|state| !state.ignored.is_empty()) {
        let mut names = state.ignored.clone();
        let more = names.len().saturating_sub(MAX_LISTED_FILES);
        names.truncate(MAX_LISTED_FILES);
        if more > 0 {
            names.push(t!("and {count} more", count = more).to_string());
        }
        let ignored = t!(
            "Files that Git ignores are deleted too: {files}",
            files = names.join(", ")
        );
        detail = format!("{detail}\n\n{ignored}").into();
    }
    (title, detail, button)
}

pub(crate) fn finish_worktree(
    finish: Finish,
    view: &Entity<ChatView>,
    workspace: &Entity<Workspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let session = view.read(cx).session().clone();
    let Some(worktree) = session.read(cx).metadata().worktree.clone() else {
        return;
    };
    let Some(window_handle) = window.window_handle().downcast::<MultiWorkspace>() else {
        return;
    };
    let store = workspace.update(cx, |workspace, cx| store_for(workspace, cx));
    if store.read(cx).is_working_in(&worktree.path, cx) {
        workspace.update(cx, |workspace, cx| {
            show_message(
                workspace,
                t!("An agent is still working in this worktree.").to_string(),
                cx,
            )
        });
        return;
    }
    if finish == Finish::Merge && unsaved_files(&worktree.path, window, cx) > 0 {
        workspace.update(cx, |workspace, cx| {
            show_message(
                workspace,
                t!("Save your files in this worktree first.").to_string(),
                cx,
            )
        });
        return;
    }
    session.update(cx, |session, cx| session.set_finishing_worktree(true, cx));
    let view = view.downgrade();
    let workspace = workspace.downgrade();
    let git = Arc::new(WorktreeGit::new(worktree.clone(), git_binary(cx)));
    let message = crate::session::display_title(&session.read(cx).metadata().title).to_string();
    window
        .spawn(cx, async move |cx| {
            let closing: Result<bool> = async {
                let state = {
                    let git = git.clone();
                    cx.background_spawn(async move { git.state().await }).await
                };
                let state = match finish {
                    Finish::Merge => Some(state?),
                    Finish::Delete => state.log_err(),
                };
                let answer = cx.update(|window, cx| {
                    let unsaved = unsaved_files(&worktree.path, window, cx);
                    let (title, detail, button) =
                        question(finish, &worktree, state.as_ref(), unsaved);
                    window.prompt(
                        PromptLevel::Warning,
                        &title,
                        Some(&detail),
                        &[
                            PromptButton::new(button),
                            PromptButton::cancel(t!("Cancel")),
                        ],
                        cx,
                    )
                })?;
                if answer.await.ok() != Some(0) {
                    return Ok(false);
                }
                cx.update(|_, cx| ensure_idle(&store, &worktree, cx))??;
                if finish == Finish::Merge {
                    let merge = {
                        let git = git.clone();
                        cx.background_spawn(async move { git.merge(&message).await })
                            .await?
                    };
                    if merge == Merge::Conflicts {
                        cx.update(|window, cx| ask_to_resolve(&view, &worktree, window, cx))?;
                        bail!(
                            "{}",
                            t!(
                                "The changes conflict with \"{base}\", so nothing was merged. Send the message in the chat box to let the agent resolve it.",
                                base = worktree.base_branch
                            )
                        );
                    }
                    cx.update(|_, cx| ensure_idle(&store, &worktree, cx))??;
                }
                // The workspace with this chat's tab closes, so the rest can't depend on either.
                cx.update(|_, cx| {
                    close_worktree(
                        finish,
                        git,
                        worktree,
                        session.clone(),
                        store,
                        window_handle,
                        cx,
                    )
                })?;
                Ok(true)
            }
            .await;
            if !matches!(closing, Ok(true)) {
                session.update(cx, |session, cx| session.set_finishing_worktree(false, cx));
            }
            if let Err(error) = closing {
                workspace
                    .update(cx, |workspace, cx| {
                        show_message(workspace, format!("{error:#}"), cx)
                    })
                    .ok();
            }
        })
        .detach();
}

fn ensure_idle(store: &Entity<AgentStore>, worktree: &ChatWorktree, cx: &App) -> Result<()> {
    ensure!(
        !store.read(cx).is_working_in(&worktree.path, cx),
        "{}",
        t!("An agent is still working in this worktree.")
    );
    Ok(())
}

fn unsaved_files(folder: &Path, window: &Window, cx: &App) -> usize {
    // The window being updated can't be read through its handle.
    let this_window = window.root::<MultiWorkspace>().flatten();
    let buffers: HashSet<_> = crate::workspace_windows(cx)
        .into_iter()
        .filter_map(|window| window.read(cx).ok())
        .chain(this_window.as_ref().map(|multi| multi.read(cx)))
        .flat_map(|multi| multi.workspaces())
        .filter(|workspace| has_folder(workspace, folder, cx))
        .flat_map(|workspace| workspace.read(cx).project().read(cx).opened_buffers(cx))
        .filter(|buffer| {
            let buffer = buffer.read(cx);
            let file = buffer.file().and_then(|file| file.as_local());
            buffer.is_dirty() && file.is_none_or(|file| file.abs_path(cx).starts_with(folder))
        })
        .collect();
    buffers.len()
}

fn ask_to_resolve(
    view: &WeakEntity<ChatView>,
    worktree: &ChatWorktree,
    window: &mut Window,
    cx: &mut App,
) {
    let message = t!(
        "Merge the branch {base} into this branch and resolve the conflicts. Keep the intent of both sides.",
        base = worktree.base_branch
    );
    view.update(cx, |view, cx| view.suggest_message(&message, window, cx))
        .log_err();
}

fn close_worktree(
    finish: Finish,
    git: Arc<WorktreeGit>,
    worktree: ChatWorktree,
    session: Entity<AgentSession>,
    store: Entity<AgentStore>,
    window_handle: WindowHandle<MultiWorkspace>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let result =
            close_and_remove(finish, git, &worktree, &session, store, window_handle, cx).await;
        session.update(cx, |session, cx| session.set_finishing_worktree(false, cx));
        result
    })
    .detach_and_log_err(cx);
}

async fn close_and_remove(
    finish: Finish,
    git: Arc<WorktreeGit>,
    worktree: &ChatWorktree,
    session: &Entity<AgentSession>,
    store: Entity<AgentStore>,
    window_handle: WindowHandle<MultiWorkspace>,
    cx: &mut AsyncApp,
) -> Result<()> {
    let closed = close_workspaces(&worktree.path, cx).await;
    let removed = match closed {
        Ok(true) => match cx.update(|cx| ensure_idle(&store, worktree, cx)) {
            Ok(()) => {
                store.update(cx, |store, cx| {
                    store.stop_idle_agents_in(&worktree.path, cx)
                });
                remove_worktree(git, finish == Finish::Delete, cx).await
            }
            Err(error) => Err(error),
        },
        Ok(false) => return Ok(()),
        Err(error) => Err(error),
    };
    if removed.is_ok() {
        store
            .update(cx, |store, cx| store.leave_worktree(worktree, cx))
            .await
            .log_err();
        cx.update(|cx| {
            git_ui_core::created_worktrees::forget_created_worktree(&worktree.path, None, cx)
        })
        .await
        .log_err();
    }
    let message = match removed {
        Ok(()) if finish == Finish::Merge => t!(
            "Merged \"{branch}\" into \"{base}\".",
            branch = worktree.branch,
            base = worktree.base_branch
        )
        .to_string(),
        Ok(()) => return show_base_chat(worktree, session.clone(), None, window_handle, cx),
        Err(error) => t!(
            "Couldn't delete the worktree at {path}: {error}",
            path = worktree.path.display(),
            error = format!("{error:#}")
        )
        .to_string(),
    };
    show_base_chat(worktree, session.clone(), Some(message), window_handle, cx)
}

/// On Windows a folder can't be deleted until the agents that ran in it are gone.
async fn remove_worktree(git: Arc<WorktreeGit>, discard: bool, cx: &mut AsyncApp) -> Result<()> {
    let mut attempt = 1;
    loop {
        let removing = git.clone();
        let removed = cx
            .background_spawn(async move { removing.remove(discard).await })
            .await;
        if removed.is_ok() || attempt == REMOVAL_ATTEMPTS || !cfg!(windows) {
            return removed;
        }
        attempt += 1;
        cx.background_executor().timer(REMOVAL_RETRY_DELAY).await;
    }
}

fn has_folder(workspace: &Entity<Workspace>, folder: &Path, cx: &App) -> bool {
    workspace
        .read(cx)
        .project()
        .read(cx)
        .visible_worktrees(cx)
        .any(|worktree| worktree.read(cx).abs_path().starts_with(folder))
}

async fn close_workspaces(folder: &Path, cx: &mut AsyncApp) -> Result<bool> {
    let open: Vec<_> = cx.update(|cx| {
        crate::workspace_windows(cx)
            .into_iter()
            .filter_map(|window| {
                let workspaces: Vec<_> = window
                    .read(cx)
                    .ok()?
                    .workspaces()
                    .filter(|workspace| has_folder(workspace, folder, cx))
                    .cloned()
                    .collect();
                (!workspaces.is_empty()).then_some((window, workspaces))
            })
            .collect()
    });
    for (window, workspaces) in open {
        let removing = window.update(cx, |multi, window, cx| {
            multi.remove(workspaces, RemovalIntent::CloseProject, window, cx)
        })?;
        if !removing.await? {
            return Ok(false);
        }
    }
    Ok(true)
}

fn show_base_chat(
    worktree: &ChatWorktree,
    session: Entity<AgentSession>,
    message: Option<String>,
    window_handle: WindowHandle<MultiWorkspace>,
    cx: &mut AsyncApp,
) -> Result<()> {
    window_handle.update(cx, |multi, window, cx| {
        let base = multi
            .workspaces()
            .find(|workspace| has_folder(workspace, &worktree.base_path, cx))
            .cloned();
        if let Some(base) = &base {
            multi.activate(base.clone(), None, window, cx);
        }
        multi.workspace().update(cx, |workspace, cx| {
            if base.is_some() {
                open_chat(workspace, session, window, cx);
            }
            if let Some(message) = message {
                show_message(workspace, message, cx);
            }
        });
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::{new_store, run_until};
    use gpui::TestAppContext;

    struct Repository {
        _directory: tempfile::TempDir,
        git: WorktreeGit,
    }

    fn run(git: &Git, args: &[&str]) -> String {
        smol::block_on(git.run(args)).unwrap()
    }

    fn write(folder: &Path, name: &str, contents: &str) {
        std::fs::write(folder.join(name), contents).unwrap();
    }

    fn read(folder: &Path, name: &str) -> Option<String> {
        std::fs::read_to_string(folder.join(name)).ok()
    }

    fn repository() -> Repository {
        let directory = tempfile::tempdir().unwrap();
        let folder = std::fs::canonicalize(directory.path()).unwrap();
        let base_path = folder.join("project");
        std::fs::create_dir_all(&base_path).unwrap();
        let base = Git::new("git".into(), base_path.clone());
        run(&base, &["init", "-q", "-b", "main"]);
        run(&base, &["config", "user.name", "a"]);
        run(&base, &["config", "user.email", "a@b"]);
        run(&base, &["config", "commit.gpgsign", "false"]);
        write(&base_path, "file.txt", "one\n");
        run(&base, &["add", "-A"]);
        run(&base, &["commit", "-qm", "start"]);
        run(&base, &["branch", "calm-river"]);
        let path = folder.join("worktrees/calm-river/project");
        run(
            &base,
            &["worktree", "add", "-q", "--detach", path.to_str().unwrap()],
        );
        let branch = smol::block_on(start_branch(&Git::new("git".into(), path.clone()))).unwrap();
        assert_eq!(branch, "calm-river-2", "the plain name is taken");
        Repository {
            _directory: directory,
            git: WorktreeGit::new(
                ChatWorktree {
                    path,
                    branch,
                    base_path,
                    base_branch: "main".into(),
                },
                "git".into(),
            ),
        }
    }

    #[test]
    fn merging_commits_first_and_leaves_nothing_behind() {
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        write(path, "file.txt", "two\n");
        write(path, "new.txt", "new\n");
        write(base, "mine.txt", "not committed\n");
        assert_eq!(
            smol::block_on(git.state()).unwrap(),
            WorktreeState {
                uncommitted: 2,
                unmerged: Some(0),
                ignored: Vec::new(),
            }
        );
        assert!(
            smol::block_on(git.remove(false)).is_err(),
            "unmerged work isn't deleted"
        );
        assert_eq!(smol::block_on(git.merge("A title")).unwrap(), Merge::Done);
        smol::block_on(git.remove(false)).unwrap();

        assert_eq!(read(base, "file.txt").unwrap(), "two\n");
        assert_eq!(read(base, "new.txt").unwrap(), "new\n");
        assert_eq!(read(base, "mine.txt").unwrap(), "not committed\n");
        assert_eq!(run(&git.in_base, &["log", "-1", "--format=%s"]), "A title");
        assert!(!path.parent().unwrap().exists());
        assert_eq!(
            run(&git.in_base, &["branch", "--format=%(refname:short)"]),
            "calm-river\nmain"
        );
    }

    fn add_worktree_again(git: &WorktreeGit) {
        let path = git.worktree.path.to_str().unwrap();
        run(
            &git.in_base,
            &["worktree", "add", "-q", path, &git.worktree.branch],
        );
    }

    #[test]
    fn commits_survive_when_the_folder_is_gone() {
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        write(path, "file.txt", "agent\n");
        run(&git.in_worktree, &["commit", "-qam", "agent"]);
        std::fs::remove_dir_all(path).unwrap();

        let state = smol::block_on(git.state()).unwrap();
        assert_eq!((state.uncommitted, state.unmerged), (0, Some(1)));
        let (_, detail, _) = question(Finish::Delete, &git.worktree, Some(&state), 0);
        assert!(detail.contains("1 commit"), "{detail}");
        assert!(smol::block_on(git.remove(false)).is_err());

        assert_eq!(smol::block_on(git.merge("A")).unwrap(), Merge::Done);
        smol::block_on(git.remove(false)).unwrap();
        assert_eq!(read(base, "file.txt").unwrap(), "agent\n");
    }

    #[test]
    fn repositories_inside_the_worktree_are_never_thrown_away() {
        let repository = repository();
        let git = &repository.git;
        let path = &git.worktree.path;
        let inner = git.in_worktree.in_directory(path.join("app"));
        run(&git.in_worktree, &["init", "-q", "app"]);
        write(inner.directory(), "main.txt", "agent\n");
        run(&inner, &["add", "-A"]);
        run(&inner, &["commit", "-qm", "inner"]);
        let error = smol::block_on(git.merge("A")).unwrap_err().to_string();
        assert!(error.contains("app"), "{error}");

        run(&git.in_worktree, &["add", "-A"]);
        run(&git.in_worktree, &["commit", "-qm", "link"]);
        assert!(smol::block_on(git.merge("A")).is_err());
        assert_eq!(read(inner.directory(), "main.txt").unwrap(), "agent\n");
    }

    #[test]
    fn submodules_need_to_be_pushed_first() {
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        let library = base.parent().unwrap().join("library.git");
        let library = library.to_str().unwrap();
        run(&git.in_base, &["clone", "-q", "--bare", ".", library]);
        let allow_files = ["-c", "protocol.file.allow=always"];
        let submodule = |git: &Git, args: &[&str]| run(git, &[&allow_files[..], args].concat());
        submodule(
            &git.in_base,
            &["submodule", "add", "-q", library, "library"],
        );
        run(&git.in_base, &["commit", "-qm", "library"]);
        run(
            &git.in_base,
            &["worktree", "remove", "--force", path.to_str().unwrap()],
        );
        run(
            &git.in_base,
            &["branch", "-qf", &git.worktree.branch, "main"],
        );
        add_worktree_again(git);
        submodule(&git.in_worktree, &["submodule", "update", "-q", "--init"]);

        write(path, "file.txt", "agent\n");
        assert_eq!(smol::block_on(git.merge("# A")).unwrap(), Merge::Done);

        let inner = git.in_worktree.in_directory(path.join("library"));
        write(inner.directory(), "file.txt", "agent\n");
        assert!(smol::block_on(git.merge("A")).is_err());
        run(&inner, &["commit", "-qam", "inner"]);
        let error = smol::block_on(git.merge("A")).unwrap_err().to_string();
        assert!(error.contains("library"), "{error}");
        run(&inner, &["push", "-q", "origin", "HEAD:refs/heads/agent"]);
        assert_eq!(smol::block_on(git.merge("A")).unwrap(), Merge::Done);
        smol::block_on(git.remove(false)).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_failing_hook_is_not_a_conflict() {
        use std::os::unix::fs::PermissionsExt as _;
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        write(path, "new.txt", "agent\n");
        run(&git.in_worktree, &["add", "-A"]);
        run(&git.in_worktree, &["commit", "-qm", "agent"]);
        write(base, "mine.txt", "user\n");
        run(&git.in_base, &["add", "-A"]);
        run(&git.in_base, &["commit", "-qm", "user"]);
        let hook = base.join(".git/hooks/commit-msg");
        std::fs::create_dir_all(hook.parent().unwrap()).unwrap();
        std::fs::write(&hook, "#!/bin/sh\necho not allowed >&2\nexit 1\n").unwrap();
        std::fs::set_permissions(&hook, std::fs::Permissions::from_mode(0o755)).unwrap();
        let error = smol::block_on(git.merge("A")).unwrap_err().to_string();
        assert!(error.contains("not allowed"), "{error}");
        assert!(run(&git.in_base, &["status", "--porcelain"]).is_empty());
    }

    #[test]
    fn conflicts_change_nothing() {
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        write(path, "file.txt", "agent\n");
        write(base, "file.txt", "user\n");
        run(&git.in_base, &["commit", "-qam", "user"]);
        write(base, "mine.txt", "not committed\n");
        let head = run(&git.in_base, &["rev-parse", "HEAD"]);

        assert_eq!(smol::block_on(git.merge("A")).unwrap(), Merge::Conflicts);
        assert_eq!(read(base, "file.txt").unwrap(), "user\n");
        assert_eq!(run(&git.in_base, &["rev-parse", "HEAD"]), head);
        assert_eq!(run(&git.in_base, &["status", "--porcelain"]), "?? mine.txt");
        assert_eq!(read(path, "file.txt").unwrap(), "agent\n");
    }

    #[test]
    fn a_merge_never_touches_the_users_unfinished_work() {
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        write(path, "file.txt", "agent\n");
        write(base, "file.txt", "user, not committed\n");
        assert!(smol::block_on(git.merge("A")).is_err());
        assert_eq!(read(base, "file.txt").unwrap(), "user, not committed\n");

        run(&git.in_base, &["checkout", "-q", "--", "file.txt"]);
        run(&git.in_base, &["switch", "-q", "-c", "elsewhere"]);
        let error = smol::block_on(git.merge("A")).unwrap_err().to_string();
        assert!(error.contains("main"), "{error}");
        assert_eq!(read(base, "file.txt").unwrap(), "one\n");
    }

    #[test]
    fn deleting_throws_the_work_away() {
        let repository = repository();
        let git = &repository.git;
        write(&git.worktree.path, "file.txt", "agent\n");
        run(&git.in_worktree, &["commit", "-qam", "agent"]);
        write(&git.worktree.path, "new.txt", "agent\n");
        smol::block_on(git.remove(true)).unwrap();
        assert!(!git.worktree.path.exists());
        assert_eq!(read(&git.worktree.base_path, "file.txt").unwrap(), "one\n");
        smol::block_on(git.remove(true)).unwrap();
    }

    #[test]
    fn unresolved_conflicts_are_never_merged() {
        let repository = repository();
        let git = &repository.git;
        let (path, base) = (&git.worktree.path, &git.worktree.base_path);
        write(path, "file.txt", "agent\n");
        write(base, "file.txt", "user\n");
        run(&git.in_base, &["commit", "-qam", "user"]);
        assert_eq!(smol::block_on(git.merge("A")).unwrap(), Merge::Conflicts);
        assert!(smol::block_on(git.in_worktree.run(&["merge", "main"])).is_err());
        assert!(smol::block_on(git.merge("A")).is_err());
        assert_eq!(read(base, "file.txt").unwrap(), "user\n");

        write(path, "file.txt", "both\n");
        run(&git.in_worktree, &["add", "-A"]);
        assert_eq!(smol::block_on(git.merge("A")).unwrap(), Merge::Done);
        assert_eq!(read(base, "file.txt").unwrap(), "both\n");
    }

    #[test]
    fn the_question_counts_everything_that_would_be_lost() {
        let repository = repository();
        let git = &repository.git;
        let path = &git.worktree.path;
        write(path, ".gitignore", ".env\n");
        write(path, ".env", "KEY=1\n");
        run(&git.in_worktree, &["add", "-A"]);
        run(&git.in_worktree, &["commit", "-qm", "agent"]);
        run(&git.in_worktree, &["switch", "-q", "--detach", "main"]);
        write(path, ".gitignore", ".env\n");
        let state = smol::block_on(git.state()).unwrap();
        assert_eq!(
            state,
            WorktreeState {
                uncommitted: 1,
                unmerged: Some(1),
                ignored: vec![".env".into()],
            }
        );
        let (_, detail, _) = question(Finish::Delete, &git.worktree, Some(&state), 0);
        assert!(
            detail.contains("1 commit") && detail.contains(".env"),
            "{detail}"
        );

        run(&git.in_base, &["branch", "-m", "main", "trunk"]);
        assert_eq!(smol::block_on(git.state()).unwrap().unmerged, None);
        smol::block_on(git.remove(true)).unwrap();
        assert!(!path.exists());
    }

    #[gpui::test]
    async fn a_worktree_chat_starts_works_and_merges_back(cx: &mut TestAppContext) {
        let repository = repository();
        let base = repository.git.worktree.base_path.clone();
        let fs = cx.update(|cx| {
            workspace::AppState::test(cx);
            editor::init(cx);
            let fs: Arc<dyn fs::Fs> =
                Arc::new(fs::RealFs::new(None, cx.background_executor().clone()));
            <dyn fs::Fs>::set_global(fs.clone(), cx);
            fs
        });
        let chats = tempfile::tempdir().unwrap();
        let store = new_store(chats.path(), cx);
        store.update(cx, |store, _| store.skip_plan_usage());
        cx.update(|cx| crate::session::set_global_store(store.clone(), cx));
        let project = project::Project::test(fs, [base.as_path()], cx).await;
        let (multi, cx) =
            cx.add_window_view(|window, cx| MultiWorkspace::test_new(project.clone(), window, cx));
        let original = multi.read_with(cx, |multi, _| multi.workspace().clone());
        run_until(cx, |cx| {
            project.read_with(cx, |project, cx| {
                project
                    .repositories(cx)
                    .values()
                    .any(|repository| repository.read(cx).branch.is_some())
            })
        });
        original.update_in(cx, |workspace, window, cx| {
            new_worktree_chat(workspace, AgentKind::Claude, window, cx)
        });
        let active_chat = |cx: &mut TestAppContext| {
            multi.read_with(cx, |multi, cx| {
                multi
                    .workspace()
                    .read(cx)
                    .active_item(cx)
                    .and_then(|item| item.downcast::<ChatView>())
            })
        };
        run_until(cx, |cx| active_chat(cx).is_some());
        let view = active_chat(cx).unwrap();
        let session = view.read_with(cx, |view, _| view.session().clone());
        let worktree = session
            .read_with(cx, |session, _| session.metadata().worktree.clone())
            .expect("the chat knows its worktree");
        assert_eq!(
            (&worktree.base_path, worktree.base_branch.as_str()),
            (&base, "main")
        );
        assert!(multi.read_with(cx, |multi, _| *multi.workspace() != original));

        write(&worktree.path, "made.txt", "by the agent\n");
        let workspace = multi.read_with(cx, |multi, _| multi.workspace().clone());
        let unsaved = workspace
            .update(cx, |workspace, cx| {
                let project = workspace.project().clone();
                project.update(cx, |project, cx| project.create_buffer(None, false, cx))
            })
            .await
            .expect("new buffer");
        unsaved.update(cx, |buffer, cx| buffer.edit([(0..0, "draft")], None, cx));
        cx.update(|window, cx| finish_worktree(Finish::Merge, &view, &workspace, window, cx));
        cx.run_until_parked();
        session.read_with(cx, |session, _| {
            assert!(
                !session.is_finishing_worktree(),
                "unsaved files stop a merge"
            )
        });
        unsaved.update(cx, |buffer, cx| buffer.edit([(0..5, "")], None, cx));
        drop(unsaved);
        cx.update(|window, cx| {
            let closed = unsaved_files(&worktree.path, window, cx);
            assert_eq!(closed, 0);
        });

        cx.update(|window, cx| finish_worktree(Finish::Merge, &view, &workspace, window, cx));
        drop((view, workspace));
        run_until(cx, |cx| cx.has_pending_prompt());
        cx.simulate_prompt_answer("Merge");
        run_until(cx, |_| !worktree.path.exists());
        run_until(cx, |cx| {
            active_chat(cx)
                .is_some_and(|view| view.read_with(cx, |view, _| *view.session() == session))
        });
        assert_eq!(read(&base, "made.txt").unwrap(), "by the agent\n");
        multi.read_with(cx, |multi, _| assert!(*multi.workspace() == original));
        session.read_with(cx, |session, _| {
            assert_eq!(session.metadata().cwd, base);
            assert_eq!(session.metadata().worktree, None);
            assert!(!session.is_finishing_worktree());
        });
    }
}
