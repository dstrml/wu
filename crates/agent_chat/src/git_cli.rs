use anyhow::{Context as _, Result, bail};
use gpui::App;
use smol::io::AsyncWriteExt as _;
use std::{
    ffi::{OsStr, OsString},
    path::{Path, PathBuf},
    process::Output,
};
use util::{
    ResultExt as _,
    command::{Stdio, new_command},
};

pub(crate) fn git_binary(cx: &App) -> PathBuf {
    if cfg!(target_os = "macos") && option_env!("ZED_BUNDLE") == Some("true") {
        cx.path_for_auxiliary_executable("git").log_err()
    } else {
        None
    }
    .unwrap_or_else(|| PathBuf::from("git"))
}

#[derive(Clone)]
pub(crate) struct Git {
    binary: PathBuf,
    directory: PathBuf,
    envs: Vec<(&'static str, OsString)>,
    configuration: Vec<&'static str>,
}

impl Git {
    pub fn new(binary: PathBuf, directory: impl Into<PathBuf>) -> Self {
        Self {
            binary,
            directory: directory.into(),
            envs: Vec::new(),
            configuration: Vec::new(),
        }
    }

    pub fn directory(&self) -> &Path {
        &self.directory
    }

    pub fn in_directory(&self, directory: impl Into<PathBuf>) -> Self {
        Self {
            directory: directory.into(),
            ..self.clone()
        }
    }

    pub fn env(mut self, key: &'static str, value: impl Into<OsString>) -> Self {
        self.envs.push((key, value.into()));
        self
    }

    pub fn configure(mut self, setting: &'static str) -> Self {
        self.configuration.extend(["-c", setting]);
        self
    }

    pub async fn output<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        input: Option<&[u8]>,
    ) -> Result<Output> {
        let mut command = new_command(&self.binary);
        command
            .current_dir(&self.directory)
            .args([
                "--no-optional-locks",
                "--no-pager",
                "-c",
                "core.fsmonitor=false",
                "-c",
                "core.quotePath=false",
            ])
            .args(&self.configuration)
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .envs(self.envs.iter().map(|(key, value)| (key, value)))
            .stdin(if input.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        let Some(input) = input else {
            return Ok(command.output().await?);
        };
        let mut process = command.spawn()?;
        let mut stdin = process.stdin.take().context("git has no stdin")?;
        let (written, output) = futures::join!(
            async move {
                stdin.write_all(input).await?;
                stdin.close().await
            },
            process.output()
        );
        let output = output?;
        if output.status.success() {
            written?;
        }
        Ok(output)
    }

    pub async fn bytes<S: AsRef<OsStr>>(
        &self,
        args: &[S],
        input: Option<&[u8]>,
    ) -> Result<Vec<u8>> {
        let output = self.output(args, input).await?;
        if !output.status.success() {
            let mut message = String::from_utf8_lossy(&output.stderr).trim().to_string();
            if message.is_empty() {
                message = String::from_utf8_lossy(&output.stdout).trim().to_string();
            }
            if message.is_empty() {
                let command = args.first().map(|name| name.as_ref().to_string_lossy());
                message = format!(
                    "git {} failed ({})",
                    command.unwrap_or_default(),
                    output.status
                );
            }
            bail!("{message}");
        }
        Ok(output.stdout)
    }

    pub async fn run<S: AsRef<OsStr>>(&self, args: &[S]) -> Result<String> {
        let output = self.bytes(args, None).await?;
        Ok(String::from_utf8(output)?
            .trim_end_matches(['\r', '\n'])
            .to_string())
    }
}
