use super::register_wu_scheme;
use anyhow::Result;
use gpui::{AppContext as _, AsyncApp, Context, PromptButton, PromptLevel, Window, actions};
use i18n::t;
use release_channel::ReleaseChannel;
use std::ffi::OsStr;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use util::ResultExt;
use workspace::notifications::simple_message_notification::MessageNotification;
use workspace::notifications::{DetachAndPromptErr, NotificationId};
use workspace::{Toast, Workspace};

actions!(
    cli,
    [
        /// Installs the Wu CLI tool to the system PATH.
        InstallCliBinary,
    ]
);

const CANT_INSTALL_DOCS_URL: &str =
    "https://github.com/dstrml/wu/blob/main/docs/INSTALL.md#command-line";

fn user_bin_dir(path_variable: &OsStr, home_dir: &Path) -> Option<PathBuf> {
    let user_dirs = [home_dir.join(".local/bin"), home_dir.join("bin")];
    std::env::split_paths(path_variable).find(|dir| user_dirs.contains(dir))
}

async fn link_in_user_dir(cli_path: &Path, bin_dir: &Path) -> Result<PathBuf> {
    let link_path = bin_dir.join("wu");
    if let Ok(target) = smol::fs::read_link(&link_path).await {
        if target == cli_path {
            return Ok(link_path);
        }
        smol::fs::remove_file(&link_path).await?;
    }
    smol::fs::create_dir_all(bin_dir).await?;
    smol::fs::unix::symlink(cli_path, &link_path).await?;
    Ok(link_path)
}

/// Attempts to install the CLI symlink. Returns the installed path on success,
/// or `None` if the user dismissed the macOS administrator authentication
/// prompt. Returns an error if the install could not be completed, most
/// commonly because the user is not an admin.
async fn install_script(cx: &AsyncApp) -> Result<Option<PathBuf>> {
    let cli_path = cx.update(|cx| cx.path_for_auxiliary_executable("cli"))?;
    let link_path = Path::new("/usr/local/bin/wu");
    let bin_dir_path = link_path.parent().unwrap();

    // Don't re-create symlink if it points to the same CLI binary.
    if smol::fs::read_link(link_path).await.ok().as_ref() == Some(&cli_path) {
        return Ok(Some(link_path.into()));
    }

    if smol::fs::symlink_metadata(link_path).await.is_err()
        && let Some(user_bin_dir) = std::env::var_os("PATH")
            .and_then(|path_variable| user_bin_dir(&path_variable, util::paths::home_dir()))
        && let Some(user_link_path) = link_in_user_dir(&cli_path, &user_bin_dir).await.log_err()
    {
        return Ok(Some(user_link_path));
    }

    // If the symlink is not there or is outdated, first try replacing it
    // without escalating.
    smol::fs::remove_file(link_path).await.log_err();
    if smol::fs::unix::symlink(&cli_path, link_path)
        .await
        .log_err()
        .is_some()
    {
        return Ok(Some(link_path.into()));
    }

    // The symlink could not be created without escalating, so use osascript
    // with admin privileges to create it.
    let output = smol::process::Command::new("/usr/bin/osascript")
        .args([
            "-e",
            &format!(
                "do shell script \" \
                    mkdir -p \'{}\' && \
                    ln -sf \'{}\' \'{}\' \
                \" with administrator privileges",
                bin_dir_path.to_string_lossy(),
                cli_path.to_string_lossy(),
                link_path.to_string_lossy(),
            ),
        ])
        .output()
        .await?;

    if output.status.success() {
        return Ok(Some(link_path.into()));
    }

    // osascript reports "User canceled." (error -128) when the administrator
    // prompt is dismissed. Treat that as a cancellation rather than a failure
    // so we don't show an error the user already chose to avoid.
    let stderr = String::from_utf8_lossy(&output.stderr);
    if stderr.contains("User canceled") || stderr.contains("-128") {
        return Ok(None);
    }

    // The privileged write failed, most commonly because the user is not an
    // admin.
    anyhow::bail!("error running osascript: {}", stderr.trim());
}

pub fn install_cli_binary(window: &mut Window, cx: &mut Context<Workspace>) {
    cx.spawn_in(window, async move |workspace, cx| {
        if cfg!(any(target_os = "linux", target_os = "freebsd")) {
            let prompt = cx.prompt(
                PromptLevel::Warning,
                &t!("CLI should already be installed"),
                Some(&t!(
                    "If you installed Wu from our official release add ~/.local/bin to your PATH.\n\nIf you installed Wu from a different source like your package manager, then you may need to create an alias/symlink manually.\n\nDepending on your package manager, the CLI might be named zeditor, zedit, zed-editor or something else."
                )),
                &[PromptButton::ok(t!("OK"))],
            );
            cx.background_spawn(prompt).detach();
            return Ok(());
        }
        let path = match install_script(cx.deref()).await {
            Ok(Some(path)) => path,
            // The user dismissed the administrator prompt; nothing to do.
            Ok(None) => return Ok(()),
            Err(error) => {
                log::error!("failed to install wu CLI: {error:#}");
                workspace.update(cx, |workspace, cx| {
                    struct CliInstallFailed;

                    workspace.show_notification(
                        NotificationId::unique::<CliInstallFailed>(),
                        cx,
                        |cx| {
                            cx.new(|cx| {
                                MessageNotification::new(
                                    t!("You can add `wu` to your PATH manually."),
                                    cx,
                                )
                                .with_title(t!("Couldn't install the Wu CLI"))
                                .more_info_message(t!("Show me how"))
                                .more_info_url(CANT_INSTALL_DOCS_URL)
                            })
                        },
                    );
                })?;
                return Ok(());
            }
        };

        workspace.update_in(cx, |workspace, _, cx| {
            struct InstalledZedCli;

            workspace.show_toast(
                Toast::new(
                    NotificationId::unique::<InstalledZedCli>(),
                    t!(
                        "Installed `wu` to {path}. You can launch {app} from your terminal.",
                        path = path.to_string_lossy(),
                        app = ReleaseChannel::global(cx).display_name()
                    )
                    .to_string(),
                ),
                cx,
            )
        })?;
        register_wu_scheme(cx).await.log_err();
        Ok(())
    })
    .detach_and_prompt_err(&t!("Cannot install the Wu CLI"), window, cx, |_, _, _| None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_bin_dir_must_be_on_the_path() {
        let home = Path::new("/Users/me");
        let find = |path: &str| user_bin_dir(OsStr::new(path), home);

        assert_eq!(find("/usr/local/bin:/usr/bin:/Users/other/bin"), None);
        assert_eq!(
            find("/usr/bin:/Users/me/.local/bin/"),
            Some(home.join(".local/bin"))
        );
        assert_eq!(
            find("/Users/me/bin:/Users/me/.local/bin"),
            Some(home.join("bin"))
        );
    }

    #[test]
    fn linking_replaces_old_links_but_not_files() -> Result<()> {
        let root = tempfile::tempdir()?;
        let bin_dir = root.path().join(".local/bin");
        let link_path = bin_dir.join("wu");

        smol::block_on(async {
            for cli_path in ["/old/cli", "/new/cli", "/new/cli"] {
                let linked = link_in_user_dir(Path::new(cli_path), &bin_dir).await?;
                assert_eq!(linked, link_path);
                assert_eq!(std::fs::read_link(&link_path)?, Path::new(cli_path));
            }

            std::fs::remove_file(&link_path)?;
            std::fs::write(&link_path, "my script")?;
            assert!(
                link_in_user_dir(Path::new("/new/cli"), &bin_dir)
                    .await
                    .is_err()
            );
            assert_eq!(std::fs::read_to_string(&link_path)?, "my script");
            Ok(())
        })
    }
}
