use anyhow::Result;
use gpui::AsyncApp;
use language::{LspAdapterDelegate, LspInstaller, Toolchain};
use lsp::LanguageServerBinary;
use node_runtime::{NodeRuntime, VersionStrategy};
use semver::Version;
use std::{
    future::Future,
    path::{Path, PathBuf},
    sync::Arc,
};
use util::{ResultExt, maybe};

pub(crate) struct NpmServer {
    pub package: &'static str,
    pub executable: &'static str,
    pub script: &'static str,
}

pub(crate) struct NpmLspAdapter<T> {
    pub server: &'static NpmServer,
    pub node: NodeRuntime,
    pub configuration: T,
}

async fn managed_binary(node: &NodeRuntime, path: &Path) -> Result<LanguageServerBinary> {
    Ok(LanguageServerBinary {
        path: node.binary_path().await?,
        env: None,
        arguments: vec![path.into(), "--stdio".into()],
    })
}

impl<T: Send + Sync> LspInstaller for NpmLspAdapter<T> {
    type BinaryVersion = Version;

    async fn fetch_latest_server_version(
        &self,
        _: &Arc<dyn LspAdapterDelegate>,
        _: bool,
        _: &mut AsyncApp,
    ) -> Result<Self::BinaryVersion> {
        self.node
            .npm_package_latest_version(self.server.package)
            .await
    }

    async fn check_if_user_installed(
        &self,
        delegate: &Arc<dyn LspAdapterDelegate>,
        _: Option<Toolchain>,
        _: &AsyncApp,
    ) -> Option<LanguageServerBinary> {
        let path = delegate.which(self.server.executable.as_ref()).await?;
        let env = delegate.shell_env().await;

        Some(LanguageServerBinary {
            path,
            env: Some(env),
            arguments: vec!["--stdio".into()],
        })
    }

    fn fetch_server_binary(
        &self,
        _latest_version: Self::BinaryVersion,
        container_dir: PathBuf,
        _: &Arc<dyn LspAdapterDelegate>,
    ) -> impl Send + Future<Output = Result<LanguageServerBinary>> + use<T> {
        let node = self.node.clone();
        let server = self.server;

        async move {
            let server_path = container_dir.join(server.script);

            node.npm_install_latest_packages(&container_dir, &[server.package])
                .await?;

            managed_binary(&node, &server_path).await
        }
    }

    fn check_if_version_installed(
        &self,
        version: &Self::BinaryVersion,
        container_dir: &PathBuf,
        _: &Arc<dyn LspAdapterDelegate>,
    ) -> impl Send + Future<Output = Option<LanguageServerBinary>> + use<T> {
        let node = self.node.clone();
        let server = self.server;
        let version = version.clone();
        let container_dir = container_dir.clone();

        async move {
            let server_path = container_dir.join(server.script);

            let should_install_language_server = node
                .should_install_npm_package(
                    server.package,
                    &server_path,
                    &container_dir,
                    VersionStrategy::Latest(&version),
                )
                .await;

            if should_install_language_server {
                None
            } else {
                managed_binary(&node, &server_path).await.ok()
            }
        }
    }

    async fn cached_server_binary(
        &self,
        container_dir: PathBuf,
        _: &dyn LspAdapterDelegate,
    ) -> Option<LanguageServerBinary> {
        let path = container_dir.join(self.server.script);
        maybe!(async {
            anyhow::ensure!(path.exists(), "missing executable in directory {path:?}");
            managed_binary(&self.node, &path).await
        })
        .await
        .log_err()
    }
}
