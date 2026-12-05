macro_rules! extension_linker {
    () => {
        pub fn linker(executor: &BackgroundExecutor) -> &'static Linker<WasmState> {
            static LINKER: OnceLock<Linker<WasmState>> = OnceLock::new();
            LINKER.get_or_init(|| {
                super::new_linker(executor, |linker| {
                    Extension::add_to_linker::<_, WasmState>(linker, |s| s)
                })
            })
        }
    };
}

macro_rules! forward_worktree {
    () => {
        impl HostWorktree for WasmState {
            async fn id(
                &mut self,
                delegate: Resource<Arc<dyn WorktreeDelegate>>,
            ) -> wasmtime::Result<u64> {
                latest::HostWorktree::id(self, delegate).await
            }

            async fn root_path(
                &mut self,
                delegate: Resource<Arc<dyn WorktreeDelegate>>,
            ) -> wasmtime::Result<String> {
                latest::HostWorktree::root_path(self, delegate).await
            }

            async fn read_text_file(
                &mut self,
                delegate: Resource<Arc<dyn WorktreeDelegate>>,
                path: String,
            ) -> wasmtime::Result<Result<String, String>> {
                latest::HostWorktree::read_text_file(self, delegate, path).await
            }

            async fn shell_env(
                &mut self,
                delegate: Resource<Arc<dyn WorktreeDelegate>>,
            ) -> wasmtime::Result<EnvVars> {
                latest::HostWorktree::shell_env(self, delegate).await
            }

            async fn which(
                &mut self,
                delegate: Resource<Arc<dyn WorktreeDelegate>>,
                binary_name: String,
            ) -> wasmtime::Result<Option<String>> {
                latest::HostWorktree::which(self, delegate, binary_name).await
            }

            async fn drop(&mut self, _worktree: Resource<Worktree>) -> wasmtime::Result<()> {
                // We only ever hand out borrows of worktrees.
                Ok(())
            }
        }
    };
}

macro_rules! forward_project {
    () => {
        impl HostProject for WasmState {
            async fn worktree_ids(
                &mut self,
                project: Resource<ExtensionProject>,
            ) -> wasmtime::Result<Vec<u64>> {
                latest::HostProject::worktree_ids(self, project).await
            }

            async fn drop(&mut self, _project: Resource<Project>) -> wasmtime::Result<()> {
                // We only ever hand out borrows of projects.
                Ok(())
            }
        }
    };
}

macro_rules! forward_key_value_store {
    () => {
        impl HostKeyValueStore for WasmState {
            async fn insert(
                &mut self,
                kv_store: Resource<ExtensionKeyValueStore>,
                key: String,
                value: String,
            ) -> wasmtime::Result<Result<(), String>> {
                latest::HostKeyValueStore::insert(self, kv_store, key, value).await
            }

            async fn drop(
                &mut self,
                _worktree: Resource<ExtensionKeyValueStore>,
            ) -> wasmtime::Result<()> {
                // We only ever hand out borrows of key-value stores.
                Ok(())
            }
        }
    };
}

macro_rules! forward_extension_imports {
    () => {
        impl ExtensionImports for WasmState {
            async fn get_settings(
                &mut self,
                location: Option<self::SettingsLocation>,
                category: String,
                key: Option<String>,
            ) -> wasmtime::Result<Result<String, String>> {
                latest::ExtensionImports::get_settings(
                    self,
                    location.map(|location| location.into()),
                    category,
                    key,
                )
                .await
            }

            async fn set_language_server_installation_status(
                &mut self,
                server_name: String,
                status: LanguageServerInstallationStatus,
            ) -> wasmtime::Result<()> {
                latest::ExtensionImports::set_language_server_installation_status(
                    self,
                    server_name,
                    status.into(),
                )
                .await
            }

            async fn download_file(
                &mut self,
                url: String,
                path: String,
                file_type: DownloadedFileType,
            ) -> wasmtime::Result<Result<(), String>> {
                latest::ExtensionImports::download_file(self, url, path, file_type.into()).await
            }

            async fn make_file_executable(
                &mut self,
                path: String,
            ) -> wasmtime::Result<Result<(), String>> {
                latest::ExtensionImports::make_file_executable(self, path).await
            }
        }
    };
}

macro_rules! convert_installation_status {
    () => {
        impl From<LanguageServerInstallationStatus> for latest::LanguageServerInstallationStatus {
            fn from(value: LanguageServerInstallationStatus) -> Self {
                match value {
                    LanguageServerInstallationStatus::None => Self::None,
                    LanguageServerInstallationStatus::Downloading => Self::Downloading,
                    LanguageServerInstallationStatus::CheckingForUpdate => Self::CheckingForUpdate,
                    LanguageServerInstallationStatus::Failed(message) => Self::Failed(message),
                }
            }
        }
    };
}

macro_rules! convert_downloaded_file_type {
    () => {
        impl From<DownloadedFileType> for latest::DownloadedFileType {
            fn from(value: DownloadedFileType) -> Self {
                match value {
                    DownloadedFileType::Gzip => Self::Gzip,
                    DownloadedFileType::GzipTar => Self::GzipTar,
                    DownloadedFileType::Zip => Self::Zip,
                    DownloadedFileType::Uncompressed => Self::Uncompressed,
                }
            }
        }
    };
}

macro_rules! convert_label_literal {
    () => {
        impl From<CodeLabelSpanLiteral> for latest::CodeLabelSpanLiteral {
            fn from(value: CodeLabelSpanLiteral) -> Self {
                Self {
                    text: value.text,
                    highlight_name: value.highlight_name,
                }
            }
        }
    };
}

macro_rules! convert_command {
    () => {
        impl From<Command> for latest::Command {
            fn from(value: Command) -> Self {
                Self {
                    command: value.command,
                    args: value.args,
                    env: value.env,
                }
            }
        }
    };
}
