use std::{
    collections::HashMap,
    ffi::OsStr,
    path::{Path, PathBuf},
    process::{ExitStatus, Output},
    sync::{Arc, Mutex},
};

#[cfg(not(target_os = "windows"))]
use std::{
    fs as std_fs,
    time::{SystemTime, UNIX_EPOCH},
};

use async_trait::async_trait;
use fs::{FakeFs, Fs};
use gpui::{AppContext, TestAppContext};
use http_client::{AsyncBody, FakeHttpClient, HttpClient};
use indoc::indoc;
use project::{
    ProjectEnvironment,
    worktree_store::{WorktreeIdCounter, WorktreeStore},
};
use serde_json_lenient::Value;
use util::{command::Command, paths::SanitizedPath};

use crate::{
    DevContainerConfig, DevContainerContext,
    command_json::CommandRunner,
    devcontainer_api::{DevContainerError, DevContainerUp},
    devcontainer_json::MountDefinition,
    devcontainer_manifest::{
        ConfigStatus, DevContainerManifest, DockerBuildResources, DockerComposeResources,
        DockerInspect, dockerfile_inject_alias, escape_compose_interpolation, extract_feature_id,
        find_primary_service, get_remote_user_from_config, image_from_dockerfile,
        is_local_feature_ref, resolve_compose_dockerfile,
    },
    docker::{
        DockerClient, DockerComposeConfig, DockerComposeService, DockerComposeServiceBuild,
        DockerComposeVolume, DockerConfigLabels, DockerInspectConfig, DockerInspectMount, DockerPs,
    },
    oci::TokenResponse,
};
#[cfg(not(target_os = "windows"))]
const TEST_PROJECT_PATH: &str = "/path/to/local/project";
#[cfg(target_os = "windows")]
const TEST_PROJECT_PATH: &str = r#"C:\\path\to\local\project"#;

async fn build_tarball(content: Vec<(&str, &str)>) -> Vec<u8> {
    let buffer = futures::io::Cursor::new(Vec::new());
    let mut builder = async_tar::Builder::new(buffer);
    for (file_name, content) in content {
        if content.is_empty() {
            let mut header = async_tar::Header::new_gnu();
            header.set_size(0);
            header.set_mode(0o755);
            header.set_entry_type(async_tar::EntryType::Directory);
            header.set_cksum();
            builder
                .append_data(&mut header, file_name, &[] as &[u8])
                .await
                .unwrap();
        } else {
            let data = content.as_bytes();
            let mut header = async_tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o755);
            header.set_entry_type(async_tar::EntryType::Regular);
            header.set_cksum();
            builder
                .append_data(&mut header, file_name, data)
                .await
                .unwrap();
        }
    }
    let buffer = builder.into_inner().await.unwrap();
    buffer.into_inner()
}

fn test_project_filename() -> String {
    PathBuf::from(TEST_PROJECT_PATH)
        .file_name()
        .expect("is valid")
        .display()
        .to_string()
}

async fn init_devcontainer_config(
    fs: &Arc<FakeFs>,
    devcontainer_contents: &str,
) -> DevContainerConfig {
    fs.insert_tree(
        format!("{TEST_PROJECT_PATH}/.devcontainer"),
        serde_json::json!({"devcontainer.json": devcontainer_contents}),
    )
    .await;

    DevContainerConfig::default_config()
}

struct TestDependencies {
    fs: Arc<FakeFs>,
    _http_client: Arc<dyn HttpClient>,
    docker: Arc<FakeDocker>,
    command_runner: Arc<TestCommandRunner>,
}

async fn init_default_devcontainer_manifest(
    cx: &mut TestAppContext,
    devcontainer_contents: &str,
) -> Result<(TestDependencies, DevContainerManifest), DevContainerError> {
    let fs = FakeFs::new(cx.executor());
    let http_client = fake_http_client();
    let command_runner = Arc::new(TestCommandRunner::new());
    let docker = Arc::new(FakeDocker::new());
    let environment = HashMap::new();

    init_devcontainer_manifest(
        cx,
        fs,
        http_client,
        docker,
        command_runner,
        environment,
        devcontainer_contents,
    )
    .await
}

async fn init_devcontainer_manifest(
    cx: &mut TestAppContext,
    fs: Arc<FakeFs>,
    http_client: Arc<dyn HttpClient>,
    docker_client: Arc<FakeDocker>,
    command_runner: Arc<TestCommandRunner>,
    environment: HashMap<String, String>,
    devcontainer_contents: &str,
) -> Result<(TestDependencies, DevContainerManifest), DevContainerError> {
    let local_config = init_devcontainer_config(&fs, devcontainer_contents).await;
    let project_path = SanitizedPath::new_arc(&PathBuf::from(TEST_PROJECT_PATH));
    let worktree_store =
        cx.new(|_cx| WorktreeStore::local(false, fs.clone(), WorktreeIdCounter::default()));
    let project_environment =
        cx.new(|cx| ProjectEnvironment::new(None, worktree_store.downgrade(), None, false, cx));

    let context = DevContainerContext {
        project_directory: SanitizedPath::cast_arc(project_path),
        use_podman: false,
        use_buildkit: None,
        fs: fs.clone(),
        http_client: http_client.clone(),
        environment: project_environment.downgrade(),
    };

    let test_dependencies = TestDependencies {
        fs: fs.clone(),
        _http_client: http_client.clone(),
        docker: docker_client.clone(),
        command_runner: command_runner.clone(),
    };
    let manifest = DevContainerManifest::new(
        &context,
        environment,
        docker_client,
        command_runner,
        local_config,
        &PathBuf::from(TEST_PROJECT_PATH),
    )
    .await?;

    Ok((test_dependencies, manifest))
}

#[gpui::test]
async fn should_get_remote_user_from_devcontainer_if_available(cx: &mut TestAppContext) {
    let (_, devcontainer_manifest) = init_default_devcontainer_manifest(
        cx,
        r#"
// These are some external comments. serde_lenient should handle them
{
    // These are some internal comments
    "image": "image",
    "remoteUser": "root",
}
            "#,
    )
    .await
    .unwrap();

    let mut metadata = HashMap::new();
    metadata.insert(
        "remoteUser".to_string(),
        serde_json_lenient::Value::String("vsCode".to_string()),
    );
    let given_docker_config = DockerInspect {
        id: "docker_id".to_string(),
        config: DockerInspectConfig {
            labels: DockerConfigLabels {
                metadata: Some(vec![metadata]),
            },
            image_user: None,
            env: Vec::new(),
        },
        mounts: None,
        state: None,
    };

    let remote_user =
        get_remote_user_from_config(&given_docker_config, &devcontainer_manifest).unwrap();

    assert_eq!(remote_user, "root".to_string())
}

#[gpui::test]
async fn should_get_remote_user_from_docker_config(cx: &mut TestAppContext) {
    let (_, devcontainer_manifest) = init_default_devcontainer_manifest(cx, "{}").await.unwrap();
    let mut metadata = HashMap::new();
    metadata.insert(
        "remoteUser".to_string(),
        serde_json_lenient::Value::String("vsCode".to_string()),
    );
    let given_docker_config = DockerInspect {
        id: "docker_id".to_string(),
        config: DockerInspectConfig {
            labels: DockerConfigLabels {
                metadata: Some(vec![metadata]),
            },
            image_user: None,
            env: Vec::new(),
        },
        mounts: None,
        state: None,
    };

    let remote_user = get_remote_user_from_config(&given_docker_config, &devcontainer_manifest);

    assert!(remote_user.is_ok());
    let remote_user = remote_user.expect("ok");
    assert_eq!(&remote_user, "vsCode")
}

#[test]
fn should_extract_feature_id_from_references() {
    assert_eq!(
        extract_feature_id("ghcr.io/devcontainers/features/aws-cli:1"),
        "aws-cli"
    );
    assert_eq!(
        extract_feature_id("ghcr.io/devcontainers/features/go"),
        "go"
    );
    assert_eq!(extract_feature_id("ghcr.io/user/repo/node:18.0.0"), "node");
    assert_eq!(extract_feature_id("./myFeature"), "myFeature");
    assert_eq!(
        extract_feature_id("ghcr.io/devcontainers/features/rust@sha256:abc123"),
        "rust"
    );
}

#[test]
fn should_identify_local_feature_refs() {
    assert!(is_local_feature_ref("./lsp-devtools"));
    assert!(is_local_feature_ref("./some/nested/feature"));
    assert!(is_local_feature_ref("../sibling-feature"));
    assert!(!is_local_feature_ref("ghcr.io/devcontainers/features/go:1"));
    assert!(!is_local_feature_ref("ghcr.io/user/repo/node:18.0.0"));
    assert!(!is_local_feature_ref("https://example.com/feature.tgz"));
}

#[gpui::test]
async fn should_create_correct_docker_run_command(cx: &mut TestAppContext) {
    let mut metadata = HashMap::new();
    metadata.insert(
        "remoteUser".to_string(),
        serde_json_lenient::Value::String("vsCode".to_string()),
    );

    let (_, devcontainer_manifest) = init_default_devcontainer_manifest(
        cx,
        r#"{
                    "name": "TODO"
                }"#,
    )
    .await
    .unwrap();
    let build_resources = DockerBuildResources {
        image: DockerInspect {
            id: "mcr.microsoft.com/devcontainers/base:ubuntu".to_string(),
            config: DockerInspectConfig {
                labels: DockerConfigLabels {
                    metadata: None,
                    },
                image_user: None,
                env: Vec::new(),
            },
            mounts: None,
            state: None,
        },
        image_tag: "mcr.microsoft.com/devcontainers/base:ubuntu".to_string(),
        additional_mounts: vec![],
        container_env: HashMap::new(),
        privileged: false,
        init: false,
        cap_add: vec!["SYS_PTRACE".to_string()],
        security_opt: vec!["seccomp=unconfined".to_string()],
        entrypoint_script: Some("echo Container started\n    trap \"exit 0\" 15\n    exec \"$@\"\n    while sleep 1 & wait $!; do :; done".to_string()),
    };
    let docker_run_command = devcontainer_manifest.create_docker_run_command(build_resources);

    assert!(docker_run_command.is_ok());
    let docker_run_command = docker_run_command.expect("ok");

    assert_eq!(docker_run_command.get_program(), "docker");
    let expected_local_folder_label = format!(
        "devcontainer.local_folder={}",
        super::normalize_label_path(TEST_PROJECT_PATH)
    );
    let expected_config_file_path = PathBuf::from(TEST_PROJECT_PATH)
        .join(".devcontainer")
        .join("devcontainer.json");
    let expected_config_file_label = format!(
        "devcontainer.config_file={}",
        super::normalize_label_path(&expected_config_file_path.display().to_string())
    );
    assert_eq!(
        docker_run_command.get_args().collect::<Vec<&OsStr>>(),
        vec![
            OsStr::new("run"),
            OsStr::new("--sig-proxy=false"),
            OsStr::new("-d"),
            OsStr::new("--mount"),
            OsStr::new(&format!(
                "type=bind,source={TEST_PROJECT_PATH},target=/workspaces/project,consistency=cached"
            )),
            OsStr::new("-l"),
            OsStr::new(&expected_local_folder_label),
            OsStr::new("-l"),
            OsStr::new(&expected_config_file_label),
            OsStr::new("--cap-add"),
            OsStr::new("SYS_PTRACE"),
            OsStr::new("--security-opt"),
            OsStr::new("seccomp=unconfined"),
            OsStr::new("--entrypoint"),
            OsStr::new("/bin/sh"),
            OsStr::new("mcr.microsoft.com/devcontainers/base:ubuntu"),
            OsStr::new("-c"),
            OsStr::new(
                "
    echo Container started
    trap \"exit 0\" 15
    exec \"$@\"
    while sleep 1 & wait $!; do :; done
                        "
                .trim()
            ),
            OsStr::new("-"),
        ]
    )
}

#[gpui::test]
async fn should_not_override_entrypoint_when_override_command_is_false(cx: &mut TestAppContext) {
    let (_, mut devcontainer_manifest) = init_default_devcontainer_manifest(
        cx,
        r#"{
                "name": "test",
                "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
                "overrideCommand": false
            }"#,
    )
    .await
    .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let base_image = DockerInspect {
        id: "mcr.microsoft.com/devcontainers/base:ubuntu".to_string(),
        config: DockerInspectConfig {
            labels: DockerConfigLabels { metadata: None },
            image_user: None,
            env: Vec::new(),
        },
        mounts: None,
        state: None,
    };

    let resources = devcontainer_manifest
        .build_merged_resources(base_image, "mcr.microsoft.com/devcontainers/base:ubuntu")
        .unwrap();
    assert!(
        resources.entrypoint_script.is_none(),
        "overrideCommand: false must not produce an entrypoint script"
    );

    let docker_run_command = devcontainer_manifest
        .create_docker_run_command(resources)
        .unwrap();
    let args: Vec<&OsStr> = docker_run_command.get_args().collect();
    assert!(
        !args.contains(&OsStr::new("--entrypoint")),
        "overrideCommand: false must not pass --entrypoint to docker run"
    );
    assert!(
        args.contains(&OsStr::new("mcr.microsoft.com/devcontainers/base:ubuntu")),
        "image id must still be present in docker run command"
    );
}

#[gpui::test]
async fn should_substitute_nonremote_variables_in_image_metadata(cx: &mut TestAppContext) {
    let (_, mut devcontainer_manifest) = init_default_devcontainer_manifest(
        cx,
        r#"{
                "image": "mcr.microsoft.com/devcontainers/base:ubuntu"
            }"#,
    )
    .await
    .unwrap();
    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let metadata = serde_json_lenient::from_str(
        r#"[
                {
                    "id": "ghcr.io/devcontainers/features/docker-in-docker:2",
                    "mounts": [
                        {
                            "source": "dind-var-lib-docker-${devcontainerId}",
                            "target": "/var/lib/docker",
                            "type": "volume"
                        }
                    ]
                },
                {
                    "containerEnv": {
                        "PATH": "/custom/bin:${PATH}"
                    }
                }
            ]"#,
    )
    .unwrap();
    let base_image = DockerInspect {
        id: "base-image-id".to_string(),
        config: DockerInspectConfig {
            labels: DockerConfigLabels {
                metadata: Some(metadata),
            },
            image_user: None,
            env: vec!["PATH=/usr/local/bin:/usr/bin".to_string()],
        },
        mounts: None,
        state: None,
    };

    let resources = devcontainer_manifest
        .build_merged_resources(base_image, "mcr.microsoft.com/devcontainers/base:ubuntu")
        .unwrap();

    assert_eq!(
        resources.additional_mounts,
        vec![MountDefinition {
            source: Some(format!(
                "dind-var-lib-docker-{}",
                devcontainer_manifest.devcontainer_id()
            )),
            target: "/var/lib/docker".to_string(),
            mount_type: Some("volume".to_string()),
            ..Default::default()
        }]
    );
    assert_eq!(
        resources.container_env.get("PATH").map(String::as_str),
        Some("/custom/bin:${PATH}")
    );
    let persisted_mount_source = resources
        .image
        .config
        .labels
        .metadata
        .as_ref()
        .and_then(|entries| entries.first())
        .and_then(|entry| entry.get("mounts"))
        .and_then(|mounts| mounts.as_array())
        .and_then(|mounts| mounts.first())
        .and_then(|mount| mount.get("source"))
        .and_then(|source| source.as_str());
    assert_eq!(
        persisted_mount_source,
        Some("dind-var-lib-docker-${devcontainerId}")
    );
}

async fn mount_options_test_resources(
    cx: &mut TestAppContext,
) -> (DevContainerManifest, DockerBuildResources) {
    let (_, mut devcontainer_manifest) = init_default_devcontainer_manifest(
        cx,
        r#"{
                "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
                "mounts": [
                    "source=/host/hooks,target=/hooks,type=bind,READONLY=false,readonly",
                    "source=/host/cache,target=/cache,type=bind,bind-propagation=rslave"
                ]
            }"#,
    )
    .await
    .unwrap();
    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let metadata = serde_json_lenient::from_str(
        r#"[
                {
                    "mounts": ["source=/host/metadata,target=/metadata,type=bind,\"ro\""]
                }
            ]"#,
    )
    .unwrap();
    let base_image = DockerInspect {
        id: "base-image-id".to_string(),
        config: DockerInspectConfig {
            labels: DockerConfigLabels {
                metadata: Some(metadata),
            },
            image_user: None,
            env: Vec::new(),
        },
        mounts: None,
        state: None,
    };
    let resources = devcontainer_manifest
        .build_merged_resources(base_image, "mcr.microsoft.com/devcontainers/base:ubuntu")
        .unwrap();
    (devcontainer_manifest, resources)
}

#[gpui::test]
async fn should_pass_mount_options_to_docker_run(cx: &mut TestAppContext) {
    let (devcontainer_manifest, resources) = mount_options_test_resources(cx).await;

    let docker_run_command = devcontainer_manifest
        .create_docker_run_command(resources)
        .unwrap();

    let args = docker_run_command.get_args().collect::<Vec<&OsStr>>();
    let mounts = args
        .iter()
        .zip(args.iter().skip(1))
        .filter(|(flag, _)| **flag == "--mount")
        .map(|(_, mount)| mount.to_str().unwrap())
        .skip(1)
        .collect::<Vec<_>>();
    assert_eq!(
        mounts,
        vec![
            "type=bind,source=/host/metadata,target=/metadata,readonly,consistency=cached",
            "type=bind,source=/host/hooks,target=/hooks,readonly,consistency=cached",
            "type=bind,source=/host/cache,target=/cache,bind-propagation=rslave,consistency=cached",
        ]
    );
}

#[gpui::test]
async fn should_pass_mount_options_to_compose_override(cx: &mut TestAppContext) {
    let (devcontainer_manifest, resources) = mount_options_test_resources(cx).await;

    let runtime_override = devcontainer_manifest
        .build_runtime_override("app", None, resources)
        .unwrap();

    let runtime_override = serde_json_lenient::to_value(&runtime_override).unwrap();
    let volumes: Vec<Value> = serde_json_lenient::from_str(
        r#"[
                { "source": "/host/metadata", "target": "/metadata", "type": "bind", "read_only": true },
                { "source": "/host/hooks", "target": "/hooks", "type": "bind", "read_only": true },
                { "source": "/host/cache", "target": "/cache", "type": "bind" }
            ]"#,
    )
    .unwrap();
    assert_eq!(
        runtime_override["services"]["app"]["volumes"],
        Value::Array(volumes)
    );
}

#[gpui::test]
async fn should_use_devcontainer_cli_post_start_marker_for_started_container(
    cx: &mut TestAppContext,
) {
    let (test_dependencies, mut devcontainer_manifest) = init_default_devcontainer_manifest(
        cx,
        r#"{
                "image": "test_image:latest",
                "postStartCommand": "echo post-start",
                "postAttachCommand": "echo post-attach"
            }"#,
    )
    .await
    .unwrap();
    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let devcontainer_up = DevContainerUp {
        started_at: Some("2026-06-23T10:00:00Z".to_string()),
        container_id: "container".to_string(),
        remote_user: "root".to_string(),
        remote_workspace_folder: "/workspaces/project".to_string(),
        extension_ids: Vec::new(),
        remote_env: HashMap::new(),
    };

    devcontainer_manifest
        .run_remote_scripts(&devcontainer_up, false, false)
        .await
        .unwrap();

    let docker_exec_commands = test_dependencies
        .docker
        .exec_commands_recorded
        .lock()
        .unwrap();
    assert_eq!(docker_exec_commands.len(), 2);
    let post_start = &docker_exec_commands[0]._inner_command;
    assert_eq!(post_start.get_program(), "/bin/sh");
    let post_start_args: Vec<_> = post_start.get_args().collect();
    assert_eq!(
        post_start_args.first().copied(),
        Some(std::ffi::OsStr::new("-c"))
    );
    let post_start_script = post_start_args
        .get(1)
        .expect("marker script")
        .to_string_lossy();
    assert!(post_start_script.contains("marker_directory=\"$home_directory/.devcontainer\""));
    assert!(post_start_script.contains("marker=\"$marker_directory/.postStartCommandMarker\""));
    assert!(!post_start_script.contains("/tmp/zed-devcontainer"));
    assert!(post_start_script.contains(
        "/bin/sh -c 'echo post-start'\ncommand_status=$?\n[ \"$command_status\" -eq 0 ] || exit \"$command_status\""
    ));
    assert!(
        post_start_script.find("echo post-start").unwrap()
            < post_start_script.find("printf '%s'").unwrap(),
        "postStartCommand marker must be written only after the command succeeds"
    );
    assert_eq!(
        docker_exec_commands[1]._inner_command.get_program(),
        "/bin/sh"
    );
    assert_eq!(
        docker_exec_commands[1]
            ._inner_command
            .get_args()
            .collect::<Vec<_>>(),
        vec![OsStr::new("-c"), OsStr::new("echo post-attach")]
    );
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_runs_command_when_marker_directory_cannot_be_created() {
    let mut command = Command::new("echo");
    command.arg("post-start");
    let script = super::post_start_marker_script(
        "2026-06-23T10:00:00Z",
        HashMap::from([("default".to_string(), command)]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, Path::new("/dev/null"));

    assert!(
        output.status.success(),
        "script should not fail when marker directory cannot be created: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "post-start\n");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_accepts_background_command() {
    let home_directory = temporary_home_directory("post-start-background");
    let started_at = "2026-06-23T10:00:00Z";
    let marker = home_directory
        .join(".devcontainer")
        .join(".postStartCommandMarker");
    let mut command = Command::new("/bin/sh");
    command.args(["-c", "true &"]);
    let script = super::post_start_marker_script(
        started_at,
        HashMap::from([("default".to_string(), command)]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, &home_directory);

    assert!(
        output.status.success(),
        "background command should be accepted: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        std_fs::read_to_string(&marker).expect("marker should be written"),
        started_at
    );

    std_fs::remove_dir_all(home_directory).expect("temporary home should be removed");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_marks_only_after_success() {
    let home_directory = temporary_home_directory("post-start-success");
    let started_at = "2026-06-23T10:00:00Z";
    let marker = home_directory
        .join(".devcontainer")
        .join(".postStartCommandMarker");
    let mut command = Command::new("echo");
    command.arg("post-start");
    let script = super::post_start_marker_script(
        started_at,
        HashMap::from([("default".to_string(), command)]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, &home_directory);
    assert!(
        output.status.success(),
        "script should run successfully: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "post-start\n");
    assert_eq!(
        std_fs::read_to_string(&marker).expect("marker should be written"),
        started_at
    );

    let output = run_shell_script(&script, &home_directory);
    assert!(
        output.status.success(),
        "script should skip successfully: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "");

    std_fs::remove_dir_all(home_directory).expect("temporary home should be removed");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_surfaces_marker_write_failure() {
    let home_directory = temporary_home_directory("post-start-marker-write-failure");
    let marker = home_directory
        .join(".devcontainer")
        .join(".postStartCommandMarker");
    std_fs::create_dir_all(&marker).expect("marker path should be a directory");
    let mut command = Command::new("echo");
    command.arg("post-start");
    let script = super::post_start_marker_script(
        "2026-06-23T10:00:00Z",
        HashMap::from([("default".to_string(), command)]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, &home_directory);

    assert!(!output.status.success());
    assert_eq!(String::from_utf8_lossy(&output.stdout), "post-start\n");
    assert!(marker.is_dir());

    std_fs::remove_dir_all(home_directory).expect("temporary home should be removed");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_does_not_mark_after_failure() {
    let home_directory = temporary_home_directory("post-start-failure");
    let marker = home_directory
        .join(".devcontainer")
        .join(".postStartCommandMarker");
    let script = super::post_start_marker_script(
        "2026-06-23T10:00:00Z",
        HashMap::from([("default".to_string(), Command::new("false"))]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, &home_directory);

    assert!(!output.status.success());
    assert!(!marker.exists());

    std_fs::remove_dir_all(home_directory).expect("temporary home should be removed");
}

#[cfg(not(target_os = "windows"))]
fn waits_for_partner(directory: &Path, own: &str, partner: &str) -> String {
    let directory = directory.display();
    format!(
        "touch '{directory}/{own}'; for attempt in $(seq 1 50); do \
             [ -e '{directory}/{partner}' ] && touch '{directory}/{own}-done' && exit 0; \
             sleep 0.1; done; exit 1"
    )
}

#[cfg(not(target_os = "windows"))]
fn shell_command(script: String) -> Command {
    let mut command = Command::new("/bin/sh");
    command.args(["-c", &script]);
    command
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_runs_object_commands_in_parallel() {
    let home_directory = temporary_home_directory("post-start-parallel");
    let marker = home_directory
        .join(".devcontainer")
        .join(".postStartCommandMarker");
    let script = super::post_start_marker_script(
        "2026-06-23T10:00:00Z",
        HashMap::from([
            (
                "first".to_string(),
                shell_command(waits_for_partner(&home_directory, "a", "b")),
            ),
            (
                "second".to_string(),
                shell_command(waits_for_partner(&home_directory, "b", "a")),
            ),
        ]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, &home_directory);

    assert!(
        output.status.success(),
        "both commands should run at once: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        marker.exists(),
        "marker should be written after both succeed"
    );
    std_fs::remove_dir_all(home_directory).expect("temporary home should be removed");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn post_start_marker_script_fails_when_one_parallel_command_fails() {
    let home_directory = temporary_home_directory("post-start-parallel-failure");
    let marker = home_directory
        .join(".devcontainer")
        .join(".postStartCommandMarker");
    let survivor = home_directory.join("survivor-ran");
    let mut succeeds = Command::new("touch");
    succeeds.arg(&survivor);
    let script = super::post_start_marker_script(
        "2026-06-23T10:00:00Z",
        HashMap::from([
            ("fails".to_string(), Command::new("false")),
            ("succeeds".to_string(), succeeds),
        ]),
    )
    .expect("script quotes");

    let output = run_shell_script(&script, &home_directory);

    assert!(!output.status.success());
    assert!(survivor.exists(), "the other command should still run");
    assert!(
        !marker.exists(),
        "marker must not be written after a failure"
    );
    std_fs::remove_dir_all(home_directory).expect("temporary home should be removed");
}

#[cfg(not(target_os = "windows"))]
#[test]
fn host_lifecycle_object_commands_run_in_parallel() {
    let directory = temporary_home_directory("initialize-parallel");
    let json = serde_json::json!({
        "first": waits_for_partner(&directory, "a", "b"),
        "second": waits_for_partner(&directory, "b", "a"),
    });
    let script: crate::devcontainer_json::LifecycleScript =
        serde_json_lenient::from_str(&json.to_string()).expect("object form parses");
    let runner: Arc<dyn CommandRunner> = Arc::new(crate::command_json::DefaultCommandRunner);

    gpui::block_on(script.run(&runner, &directory)).expect("commands run");

    assert!(directory.join("a-done").exists() && directory.join("b-done").exists());
    std_fs::remove_dir_all(directory).expect("temporary directory should be removed");
}

#[cfg(not(target_os = "windows"))]
fn run_shell_script(script: &str, home_directory: &Path) -> Output {
    let mut command = Command::new("sh");
    command.arg("-c").arg(script).env("HOME", home_directory);
    gpui::block_on(command.output()).expect("shell should run postStartCommand marker script")
}

#[cfg(not(target_os = "windows"))]
fn temporary_home_directory(prefix: &str) -> PathBuf {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system time should be after unix epoch")
        .as_nanos();
    let path = std::env::temp_dir().join(format!(
        "zed-devcontainer-{prefix}-{}-{now}",
        std::process::id()
    ));
    std_fs::create_dir_all(&path).expect("temporary home should be created");
    path
}

#[gpui::test]
async fn should_find_primary_service_in_docker_compose(cx: &mut TestAppContext) {
    // State where service not defined in dev container
    let (_, given_dev_container) = init_default_devcontainer_manifest(cx, "{}").await.unwrap();
    let given_docker_compose_config = DockerComposeResources {
        config: DockerComposeConfig {
            name: Some("devcontainers".to_string()),
            services: HashMap::new(),
            ..Default::default()
        },
        ..Default::default()
    };

    let bad_result = find_primary_service(&given_docker_compose_config, &given_dev_container);

    assert!(bad_result.is_err());

    // State where service defined in devcontainer, not found in DockerCompose config
    let (_, given_dev_container) =
        init_default_devcontainer_manifest(cx, r#"{"service": "not_found_service"}"#)
            .await
            .unwrap();
    let given_docker_compose_config = DockerComposeResources {
        config: DockerComposeConfig {
            name: Some("devcontainers".to_string()),
            services: HashMap::new(),
            ..Default::default()
        },
        ..Default::default()
    };

    let bad_result = find_primary_service(&given_docker_compose_config, &given_dev_container);

    assert!(bad_result.is_err());
    // State where service defined in devcontainer and in DockerCompose config

    let (_, given_dev_container) =
        init_default_devcontainer_manifest(cx, r#"{"service": "found_service"}"#)
            .await
            .unwrap();
    let given_docker_compose_config = DockerComposeResources {
        config: DockerComposeConfig {
            name: Some("devcontainers".to_string()),
            services: HashMap::from([("found_service".to_string(), Default::default())]),
            ..Default::default()
        },
        ..Default::default()
    };

    let (service_name, _) =
        find_primary_service(&given_docker_compose_config, &given_dev_container).unwrap();

    assert_eq!(service_name, "found_service".to_string());
}

#[gpui::test]
async fn test_nonremote_variable_replacement_with_default_mount(cx: &mut TestAppContext) {
    let fs = FakeFs::new(cx.executor());
    let given_devcontainer_contents = r#"
// These are some external comments. serde_lenient should handle them
{
    // These are some internal comments
    "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
    "name": "myDevContainer-${devcontainerId}",
    "remoteUser": "root",
    "remoteEnv": {
        "DEVCONTAINER_ID": "${devcontainerId}",
        "MYVAR2": "myvarothervalue",
        "REMOTE_WORKSPACE_FOLDER_BASENAME": "${containerWorkspaceFolderBasename}",
        "LOCAL_WORKSPACE_FOLDER_BASENAME": "${localWorkspaceFolderBasename}",
        "REMOTE_WORKSPACE_FOLDER": "${containerWorkspaceFolder}",
        "LOCAL_WORKSPACE_FOLDER": "${localWorkspaceFolder}",
        "LOCAL_ENV_VAR_1": "${localEnv:local_env_1}",
        "LOCAL_ENV_VAR_2": "${localEnv:my_other_env}",
        "LOCAL_ENV_VAR_3": "before-${localEnv:missing_local_env}-after",
        "LOCAL_ENV_VAR_4": "${localEnv:with_defaults:default}"

    }
}
                    "#;
    let (_, mut devcontainer_manifest) = init_devcontainer_manifest(
        cx,
        fs,
        fake_http_client(),
        Arc::new(FakeDocker::new()),
        Arc::new(TestCommandRunner::new()),
        HashMap::from([
            ("local_env_1".to_string(), "local_env_value1".to_string()),
            ("my_other_env".to_string(), "THISVALUEHERE".to_string()),
        ]),
        given_devcontainer_contents,
    )
    .await
    .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let ConfigStatus::VariableParsed(variable_replaced_devcontainer) =
        &devcontainer_manifest.config
    else {
        panic!("Config not parsed");
    };

    // ${devcontainerId}
    let devcontainer_id = devcontainer_manifest.devcontainer_id();
    assert_eq!(
        variable_replaced_devcontainer.name,
        Some(format!("myDevContainer-{devcontainer_id}"))
    );
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("DEVCONTAINER_ID")),
        Some(&devcontainer_id)
    );

    // ${containerWorkspaceFolderBasename}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("REMOTE_WORKSPACE_FOLDER_BASENAME")),
        Some(&test_project_filename())
    );

    // ${localWorkspaceFolderBasename}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_WORKSPACE_FOLDER_BASENAME")),
        Some(&test_project_filename())
    );

    // ${containerWorkspaceFolder}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("REMOTE_WORKSPACE_FOLDER")),
        Some(&format!("/workspaces/{}", test_project_filename()))
    );

    // ${localWorkspaceFolder}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_WORKSPACE_FOLDER")),
        // We replace backslashes with forward slashes during variable replacement for JSON safety
        Some(&TEST_PROJECT_PATH.replace("\\", "/"))
    );

    // ${localEnv:VARIABLE_NAME}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_ENV_VAR_1")),
        Some(&"local_env_value1".to_string())
    );
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_ENV_VAR_2")),
        Some(&"THISVALUEHERE".to_string())
    );
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_ENV_VAR_3")),
        Some(&"before--after".to_string())
    );
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_ENV_VAR_4")),
        Some(&"default".to_string())
    );
}

#[test]
fn escape_compose_interpolation_uses_compose_dollar_escape() {
    assert_eq!(escape_compose_interpolation("pa$word"), "pa$$word");
    assert_eq!(
        escape_compose_interpolation("${containerEnv:PATH}"),
        "$${containerEnv:PATH}"
    );
}

#[test]
fn test_replace_environment_variables() {
    let replaced = DevContainerManifest::replace_environment_variables(
        "before ${containerEnv:FOUND} middle ${containerEnv:MISSING:default-value} after${containerEnv:MISSING2}",
        "containerEnv",
        &HashMap::from([("FOUND".to_string(), "value".to_string())]),
    );

    assert_eq!(replaced, "before value middle default-value after");
}

#[test]
fn test_replace_environment_variables_supports_defaults_with_colons() {
    let replaced = DevContainerManifest::replace_environment_variables(
        "before ${containerEnv:MISSING:one:two} after",
        "containerEnv",
        &HashMap::new(),
    );

    assert_eq!(replaced, "before one:two after");
}

#[gpui::test]
async fn test_nonremote_variable_replacement_with_explicit_mount(cx: &mut TestAppContext) {
    let given_devcontainer_contents = r#"
                // These are some external comments. serde_lenient should handle them
                {
                    // These are some internal comments
                    "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
                    "name": "myDevContainer-${devcontainerId}",
                    "remoteUser": "root",
                    "remoteEnv": {
                        "DEVCONTAINER_ID": "${devcontainerId}",
                        "MYVAR2": "myvarothervalue",
                        "REMOTE_WORKSPACE_FOLDER_BASENAME": "${containerWorkspaceFolderBasename}",
                        "LOCAL_WORKSPACE_FOLDER_BASENAME": "${localWorkspaceFolderBasename}",
                        "REMOTE_WORKSPACE_FOLDER": "${containerWorkspaceFolder}",
                        "LOCAL_WORKSPACE_FOLDER": "${localWorkspaceFolder}"

                    },
                    "workspaceMount": "source=/local/folder,target=/workspace/subfolder,type=bind,consistency=cached",
                    "workspaceFolder": "/workspace/customfolder"
                }
            "#;

    let (_, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let ConfigStatus::VariableParsed(variable_replaced_devcontainer) =
        &devcontainer_manifest.config
    else {
        panic!("Config not parsed");
    };

    // ${devcontainerId}
    let devcontainer_id = devcontainer_manifest.devcontainer_id();
    assert_eq!(
        variable_replaced_devcontainer.name,
        Some(format!("myDevContainer-{devcontainer_id}"))
    );
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("DEVCONTAINER_ID")),
        Some(&devcontainer_id)
    );

    // ${containerWorkspaceFolderBasename}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("REMOTE_WORKSPACE_FOLDER_BASENAME")),
        Some(&"customfolder".to_string())
    );

    // ${localWorkspaceFolderBasename}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_WORKSPACE_FOLDER_BASENAME")),
        Some(&"project".to_string())
    );

    // ${containerWorkspaceFolder}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("REMOTE_WORKSPACE_FOLDER")),
        Some(&"/workspace/customfolder".to_string())
    );

    // ${localWorkspaceFolder}
    assert_eq!(
        variable_replaced_devcontainer
            .remote_env
            .as_ref()
            .and_then(|env| env.get("LOCAL_WORKSPACE_FOLDER")),
        // We replace backslashes with forward slashes during variable replacement for JSON safety
        Some(&TEST_PROJECT_PATH.replace("\\", "/"))
    );
}

// updateRemoteUserUID is treated as false in Windows, so this test will fail
// It is covered by test_spawns_devcontainer_with_dockerfile_and_no_update_uid
#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_spawns_devcontainer_with_dockerfile_and_features(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            /*---------------------------------------------------------------------------------------------
             *  Copyright (c) Microsoft Corporation. All rights reserved.
             *  Licensed under the MIT License. See License.txt in the project root for license information.
             *--------------------------------------------------------------------------------------------*/
            {
              "name": "cli-${devcontainerId}",
              // "image": "mcr.microsoft.com/devcontainers/typescript-node:16-bullseye",
              "build": {
                "dockerfile": "Dockerfile",
                "args": {
                  "VARIANT": "18-bookworm",
                  "FOO": "bar",
                },
              },
              "workspaceMount": "source=${localWorkspaceFolder},target=${containerWorkspaceFolder},type=bind,consistency=cached",
              "workspaceFolder": "/workspace2",
              "mounts": [
                // Keep command history across instances
                "source=dev-containers-cli-bashhistory,target=/home/node/commandhistory",
              ],

              "runArgs": [
                "--cap-add=SYS_PTRACE",
                "--sig-proxy=true",
              ],

              "forwardPorts": [
                8082,
                8083,
              ],
              "appPort": [
                8084,
                "8085:8086",
              ],

              "containerEnv": {
                "VARIABLE_VALUE": "value",
              },

              "initializeCommand": "touch IAM.md",

              "onCreateCommand": "echo 'onCreateCommand' >> ON_CREATE_COMMAND.md",

              "updateContentCommand": "echo 'updateContentCommand' >> UPDATE_CONTENT_COMMAND.md",

              "postCreateCommand": {
                "yarn": "yarn install",
                "debug": "echo 'postStartCommand' >> POST_START_COMMAND.md",
              },

              "postStartCommand": "echo 'postStartCommand' >> POST_START_COMMAND.md",

              "postAttachCommand": "echo 'postAttachCommand' >> POST_ATTACH_COMMAND.md",

              "remoteUser": "node",

              "remoteEnv": {
                "PATH": "${containerEnv:PATH}:/some/other/path",
                "OTHER_ENV": "other_env_value"
              },

              "features": {
                "ghcr.io/devcontainers/features/docker-in-docker:2": {
                  "moby": false,
                },
                "ghcr.io/devcontainers/features/go:1": {},
              },

              "customizations": {
                "vscode": {
                  "extensions": [
                    "dbaeumer.vscode-eslint",
                    "GitHub.vscode-pull-request-github",
                  ],
                },
                "zed": {
                  "extensions": ["vue", "ruby"],
                },
                "codespaces": {
                  "repositories": {
                    "devcontainers/features": {
                      "permissions": {
                        "contents": "write",
                        "workflows": "write",
                      },
                    },
                  },
                },
              },
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
#  Copyright (c) Microsoft Corporation. All rights reserved.
#  Licensed under the MIT License. See License.txt in the project root for license information.
ARG VARIANT="16-bullseye"
FROM mcr.microsoft.com/devcontainers/typescript-node:1-${VARIANT}

RUN mkdir -p /workspaces && chown node:node /workspaces

ARG USERNAME=node
USER $USERNAME

# Save command line history
RUN echo "export HISTFILE=/home/$USERNAME/commandhistory/.bash_history" >> "/home/$USERNAME/.bashrc" \
&& echo "export PROMPT_COMMAND='history -a'" >> "/home/$USERNAME/.bashrc" \
&& mkdir -p /home/$USERNAME/commandhistory \
&& touch /home/$USERNAME/commandhistory/.bash_history \
&& chown -R $USERNAME /home/$USERNAME/commandhistory
                    "#.trim().to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    assert_eq!(
        devcontainer_up.extension_ids,
        vec!["vue".to_string(), "ruby".to_string()]
    );

    let files = test_dependencies.fs.files();
    let feature_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "Dockerfile.extended")
        })
        .expect("to be found");
    let feature_dockerfile = test_dependencies.fs.load(feature_dockerfile).await.unwrap();
    assert_eq!(
        &feature_dockerfile,
        r#"ARG _DEV_CONTAINERS_BASE_IMAGE=placeholder

#  Copyright (c) Microsoft Corporation. All rights reserved.
#  Licensed under the MIT License. See License.txt in the project root for license information.
ARG VARIANT="16-bullseye"
FROM mcr.microsoft.com/devcontainers/typescript-node:1-${VARIANT} AS dev_container_auto_added_stage_label

RUN mkdir -p /workspaces && chown node:node /workspaces

ARG USERNAME=node
USER $USERNAME

# Save command line history
RUN echo "export HISTFILE=/home/$USERNAME/commandhistory/.bash_history" >> "/home/$USERNAME/.bashrc" \
&& echo "export PROMPT_COMMAND='history -a'" >> "/home/$USERNAME/.bashrc" \
&& mkdir -p /home/$USERNAME/commandhistory \
&& touch /home/$USERNAME/commandhistory/.bash_history \
&& chown -R $USERNAME /home/$USERNAME/commandhistory

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_feature_content_normalize
USER root
COPY --from=dev_containers_feature_content_source ./devcontainer-features.builtin.env /tmp/build-features/
RUN chmod -R 0755 /tmp/build-features/

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_target_stage

USER root

RUN mkdir -p /tmp/dev-container-features
COPY --from=dev_containers_feature_content_normalize /tmp/build-features/ /tmp/dev-container-features

RUN \
echo "_CONTAINER_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'root' || grep -E '^root|^[^:]*:[^:]*:root:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env && \
echo "_REMOTE_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'node' || grep -E '^node|^[^:]*:[^:]*:node:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env


RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./docker-in-docker_0,target=/tmp/build-features-src/docker-in-docker_0 \
cp -ar /tmp/build-features-src/docker-in-docker_0 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/docker-in-docker_0 \
&& cd /tmp/dev-container-features/docker-in-docker_0 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/docker-in-docker_0

RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./go_1,target=/tmp/build-features-src/go_1 \
cp -ar /tmp/build-features-src/go_1 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/go_1 \
&& cd /tmp/dev-container-features/go_1 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/go_1


ARG _DEV_CONTAINERS_IMAGE_USER=root
USER $_DEV_CONTAINERS_IMAGE_USER
"#
    );

    let uid_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "updateUID.Dockerfile")
        })
        .expect("to be found");
    let uid_dockerfile = test_dependencies.fs.load(uid_dockerfile).await.unwrap();

    assert_eq!(
        &uid_dockerfile,
        r#"ARG BASE_IMAGE
FROM $BASE_IMAGE

USER root

ARG REMOTE_USER
ARG NEW_UID
ARG NEW_GID
SHELL ["/bin/sh", "-c"]
RUN eval $(sed -n "s/${REMOTE_USER}:[^:]*:\([^:]*\):\([^:]*\):[^:]*:\([^:]*\).*/OLD_UID=\1;OLD_GID=\2;HOME_FOLDER=\3/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_UID}:.*/EXISTING_USER=\1/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_GID}:.*/EXISTING_GROUP=\1/p" /etc/group); \
	if [ -z "$OLD_UID" ]; then \
		echo "Remote user not found in /etc/passwd ($REMOTE_USER)."; \
	elif [ "$OLD_UID" = "$NEW_UID" -a "$OLD_GID" = "$NEW_GID" ]; then \
		echo "UIDs and GIDs are the same ($NEW_UID:$NEW_GID)."; \
	elif [ "$OLD_UID" != "$NEW_UID" -a -n "$EXISTING_USER" ]; then \
		echo "User with UID exists ($EXISTING_USER=$NEW_UID)."; \
	else \
		if [ "$OLD_GID" != "$NEW_GID" -a -n "$EXISTING_GROUP" ]; then \
			FREE_GID=65532; \
			while grep -q ":[^:]*:${FREE_GID}:" /etc/group; do FREE_GID=$((FREE_GID - 1)); done; \
			echo "Reassigning group $EXISTING_GROUP from GID $NEW_GID to $FREE_GID."; \
			sed -i -e "s/\(${EXISTING_GROUP}:[^:]*:\)${NEW_GID}:/\1${FREE_GID}:/" /etc/group; \
		fi; \
		echo "Updating UID:GID from $OLD_UID:$OLD_GID to $NEW_UID:$NEW_GID."; \
		sed -i -e "s/\(${REMOTE_USER}:[^:]*:\)[^:]*:[^:]*/\1${NEW_UID}:${NEW_GID}/" /etc/passwd; \
		if [ "$OLD_GID" != "$NEW_GID" ]; then \
			sed -i -e "s/\([^:]*:[^:]*:\)${OLD_GID}:/\1${NEW_GID}:/" /etc/group; \
		fi; \
		chown -R $NEW_UID:$NEW_GID $HOME_FOLDER; \
	fi;

ARG IMAGE_USER
USER $IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true

ENV DOCKER_BUILDKIT=1

ENV GOPATH=/go
ENV GOROOT=/usr/local/go
ENV PATH=/usr/local/go/bin:/go/bin:${PATH}
ENV VARIABLE_VALUE=value
"#
    );

    let golang_install_wrapper = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "devcontainer-features-install.sh")
                && f.to_str().is_some_and(|s| s.contains("/go_"))
        })
        .expect("to be found");
    let golang_install_wrapper = test_dependencies
        .fs
        .load(golang_install_wrapper)
        .await
        .unwrap();
    assert_eq!(
        &golang_install_wrapper,
        r#"#!/bin/sh
set -e

on_exit () {
    [ $? -eq 0 ] && exit
    echo 'ERROR: Feature "go" (ghcr.io/devcontainers/features/go:1) failed to install!'
}

trap on_exit EXIT

echo ===========================================================================
echo 'Feature       : go'
echo 'Id            : ghcr.io/devcontainers/features/go:1'
echo 'Options       :'
echo '    GOLANGCILINTVERSION=latest
    VERSION=latest'
echo ===========================================================================

set -a
. ../devcontainer-features.builtin.env
. ./devcontainer-features.env
set +a

chmod +x ./install.sh
./install.sh
"#
    );

    let docker_commands = test_dependencies
        .command_runner
        .commands_by_program("docker");

    let docker_run_command = docker_commands
        .iter()
        .find(|c| c.args.get(0).is_some_and(|a| a == "run"))
        .expect("found");

    let args = &docker_run_command.args;

    assert!(args.contains(&"--cap-add".to_string()));
    assert!(args.contains(&"SYS_PTRACE".to_string()));
    assert!(args.contains(&"--security-opt".to_string()));
    assert!(args.contains(&"seccomp=unconfined".to_string()));

    let metadata_arg = args
        .iter()
        .find(|a| a.starts_with("devcontainer.metadata="))
        .unwrap();
    let metadata_json = &metadata_arg["devcontainer.metadata=".len()..];
    let metadata: Vec<serde_json_lenient::Value> =
        serde_json_lenient::from_str(metadata_json).unwrap();
    assert_eq!(metadata.len(), 4);
    assert_eq!(metadata[0]["remoteUser"], "node");
    assert_eq!(
        metadata[1]["id"],
        "ghcr.io/devcontainers/features/docker-in-docker:2"
    );
    assert_eq!(metadata[1]["privileged"], true);
    assert!(metadata[1].get("containerEnv").is_none());
    assert_eq!(metadata[2]["id"], "ghcr.io/devcontainers/features/go:1");
    assert!(metadata[2].get("containerEnv").is_none());
    assert!(
        metadata[2]["capAdd"]
            .as_array()
            .unwrap()
            .contains(&serde_json_lenient::Value::String("SYS_PTRACE".to_string()))
    );
    assert_eq!(metadata[3]["remoteUser"], "node");
    assert!(metadata[3].get("onCreateCommand").is_some());

    let env_args: Vec<&String> = args
        .iter()
        .enumerate()
        .filter(|(_, a)| *a == "-e")
        .filter_map(|(i, _)| args.get(i + 1))
        .collect();
    assert!(env_args.contains(&&"VARIABLE_VALUE=value".to_string()));
    assert!(!env_args.contains(&&"DOCKER_BUILDKIT=1".to_string()));
    assert!(!env_args.contains(&&"GOPATH=/go".to_string()));
    assert!(!env_args.contains(&&"GOROOT=/usr/local/go".to_string()));

    let image_arg = args.iter().find(|a| a.contains("-features")).unwrap();
    assert!(image_arg.ends_with("-features"));

    let docker_exec_commands = test_dependencies
        .docker
        .exec_commands_recorded
        .lock()
        .unwrap();

    assert!(docker_exec_commands.iter().all(|exec| {
        exec.env
            == HashMap::from([
                ("OTHER_ENV".to_string(), "other_env_value".to_string()),
                (
                    "PATH".to_string(),
                    "/initial/path:/some/other/path".to_string(),
                ),
            ])
    }))
}

// updateRemoteUserUID is treated as false in Windows, so this test will fail
// It is covered by test_spawns_devcontainer_with_docker_compose_and_no_update_uid
#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_spawns_devcontainer_with_docker_compose(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            // For format details, see https://aka.ms/devcontainer.json. For config options, see the
            // README at: https://github.com/devcontainers/templates/tree/main/src/rust-postgres
            {
              "features": {
                "ghcr.io/devcontainers/features/aws-cli:1": {},
                "ghcr.io/devcontainers/features/docker-in-docker:2": {},
              },
              "name": "Rust and PostgreSQL",
              "dockerComposeFile": "docker-compose.yml",
              "service": "app",
              "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}",

              // Features to add to the dev container. More info: https://containers.dev/features.
              // "features": {},

              // Use 'forwardPorts' to make a list of ports inside the container available locally.
              "forwardPorts": [
                8083,
                "db:5432",
                "db:1234",
              ],

              // Use 'postCreateCommand' to run commands after the container is created.
              // "postCreateCommand": "rustc --version",

              // Configure tool-specific properties.
              // "customizations": {},

              // Uncomment to connect as root instead. More info: https://aka.ms/dev-containers-non-root.
              // "remoteUser": "root"
            }
            "#;
    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose.yml"),
            r#"
version: '3.8'

volumes:
    postgres-data:

services:
    app:
        build:
            context: .
            dockerfile: Dockerfile
        env_file:
            # Ensure that the variables in .env match the same variables in devcontainer.json
            - .env

        volumes:
            - ../..:/workspaces:cached

        # Overrides default command so things don't shut down after the process ends.
        command: sleep infinity

        # Runs app on the same network as the database container, allows "forwardPorts" in devcontainer.json function.
        network_mode: service:db

        # Use "forwardPorts" in **devcontainer.json** to forward an app port locally.
        # (Adding the "ports" property to this file will not forward from a Codespace.)

    db:
        image: postgres:14.1
        restart: unless-stopped
        volumes:
            - postgres-data:/var/lib/postgresql/data
        env_file:
            # Ensure that the variables in .env match the same variables in devcontainer.json
            - .env

        # Add "forwardPorts": ["5432"] to **devcontainer.json** to forward PostgreSQL locally.
        # (Adding the "ports" property to this file will not forward from a Codespace.)
                    "#.trim().to_string(),
        )
        .await
        .unwrap();

    test_dependencies.fs.atomic_write(
        PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
        r#"
FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm

# Include lld linker to improve build times either by using environment variable
# RUSTFLAGS="-C link-arg=-fuse-ld=lld" or with Cargo's configuration file (i.e see .cargo/config.toml).
RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
    && apt-get -y install clang lld \
    && apt-get autoremove -y && apt-get clean -y
            "#.trim().to_string()).await.unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let docker_commands = test_dependencies
        .command_runner
        .commands_by_program("docker");
    let compose_up = docker_commands
        .iter()
        .find(|c| {
            c.args.first().map(String::as_str) == Some("compose")
                && c.args.iter().any(|a| a == "up")
        })
        .expect("docker compose up command recorded");
    let project_name_idx = compose_up
        .args
        .iter()
        .position(|a| a == "--project-name")
        .expect("compose command has --project-name flag");
    assert_eq!(
        compose_up.args[project_name_idx + 1],
        "project_devcontainer",
        "compose project name should match @devcontainers/cli derivation \
             (${{folderBasename}}_devcontainer), ignoring devcontainer.json `name`"
    );

    let files = test_dependencies.fs.files();
    let feature_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "Dockerfile.extended")
        })
        .expect("to be found");
    let feature_dockerfile = test_dependencies.fs.load(feature_dockerfile).await.unwrap();
    assert_eq!(
        &feature_dockerfile,
        r#"ARG _DEV_CONTAINERS_BASE_IMAGE=placeholder

FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm AS dev_container_auto_added_stage_label

# Include lld linker to improve build times either by using environment variable
# RUSTFLAGS="-C link-arg=-fuse-ld=lld" or with Cargo's configuration file (i.e see .cargo/config.toml).
RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
    && apt-get -y install clang lld \
    && apt-get autoremove -y && apt-get clean -y

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_feature_content_normalize
USER root
COPY --from=dev_containers_feature_content_source ./devcontainer-features.builtin.env /tmp/build-features/
RUN chmod -R 0755 /tmp/build-features/

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_target_stage

USER root

RUN mkdir -p /tmp/dev-container-features
COPY --from=dev_containers_feature_content_normalize /tmp/build-features/ /tmp/dev-container-features

RUN \
echo "_CONTAINER_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'root' || grep -E '^root|^[^:]*:[^:]*:root:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env && \
echo "_REMOTE_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'vscode' || grep -E '^vscode|^[^:]*:[^:]*:vscode:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env


RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./aws-cli_0,target=/tmp/build-features-src/aws-cli_0 \
cp -ar /tmp/build-features-src/aws-cli_0 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/aws-cli_0 \
&& cd /tmp/dev-container-features/aws-cli_0 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/aws-cli_0

RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./docker-in-docker_1,target=/tmp/build-features-src/docker-in-docker_1 \
cp -ar /tmp/build-features-src/docker-in-docker_1 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/docker-in-docker_1 \
&& cd /tmp/dev-container-features/docker-in-docker_1 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/docker-in-docker_1


ARG _DEV_CONTAINERS_IMAGE_USER=root
USER $_DEV_CONTAINERS_IMAGE_USER
"#
    );

    let uid_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "updateUID.Dockerfile")
        })
        .expect("to be found");
    let uid_dockerfile = test_dependencies.fs.load(uid_dockerfile).await.unwrap();

    assert_eq!(
        &uid_dockerfile,
        r#"ARG BASE_IMAGE
FROM $BASE_IMAGE

USER root

ARG REMOTE_USER
ARG NEW_UID
ARG NEW_GID
SHELL ["/bin/sh", "-c"]
RUN eval $(sed -n "s/${REMOTE_USER}:[^:]*:\([^:]*\):\([^:]*\):[^:]*:\([^:]*\).*/OLD_UID=\1;OLD_GID=\2;HOME_FOLDER=\3/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_UID}:.*/EXISTING_USER=\1/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_GID}:.*/EXISTING_GROUP=\1/p" /etc/group); \
	if [ -z "$OLD_UID" ]; then \
		echo "Remote user not found in /etc/passwd ($REMOTE_USER)."; \
	elif [ "$OLD_UID" = "$NEW_UID" -a "$OLD_GID" = "$NEW_GID" ]; then \
		echo "UIDs and GIDs are the same ($NEW_UID:$NEW_GID)."; \
	elif [ "$OLD_UID" != "$NEW_UID" -a -n "$EXISTING_USER" ]; then \
		echo "User with UID exists ($EXISTING_USER=$NEW_UID)."; \
	else \
		if [ "$OLD_GID" != "$NEW_GID" -a -n "$EXISTING_GROUP" ]; then \
			FREE_GID=65532; \
			while grep -q ":[^:]*:${FREE_GID}:" /etc/group; do FREE_GID=$((FREE_GID - 1)); done; \
			echo "Reassigning group $EXISTING_GROUP from GID $NEW_GID to $FREE_GID."; \
			sed -i -e "s/\(${EXISTING_GROUP}:[^:]*:\)${NEW_GID}:/\1${FREE_GID}:/" /etc/group; \
		fi; \
		echo "Updating UID:GID from $OLD_UID:$OLD_GID to $NEW_UID:$NEW_GID."; \
		sed -i -e "s/\(${REMOTE_USER}:[^:]*:\)[^:]*:[^:]*/\1${NEW_UID}:${NEW_GID}/" /etc/passwd; \
		if [ "$OLD_GID" != "$NEW_GID" ]; then \
			sed -i -e "s/\([^:]*:[^:]*:\)${OLD_GID}:/\1${NEW_GID}:/" /etc/group; \
		fi; \
		chown -R $NEW_UID:$NEW_GID $HOME_FOLDER; \
	fi;

ARG IMAGE_USER
USER $IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true


ENV DOCKER_BUILDKIT=1
"#
    );

    let build_override = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "docker_compose_build.json")
        })
        .expect("to be found");
    let build_override = test_dependencies.fs.load(build_override).await.unwrap();
    let build_config: DockerComposeConfig = serde_json_lenient::from_str(&build_override).unwrap();
    let build_context = build_config
        .services
        .get("app")
        .and_then(|s| s.build.as_ref())
        .and_then(|b| b.context.clone())
        .expect("build override should have a context");
    assert_eq!(
        build_context, ".",
        "build override should preserve the original build context from docker-compose.yml"
    );

    let runtime_override = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "docker_compose_runtime.json")
        })
        .expect("to be found");
    let runtime_override = test_dependencies.fs.load(runtime_override).await.unwrap();

    let runtime_config: DockerComposeConfig =
        serde_json_lenient::from_str(&runtime_override).unwrap();

    let app_service = runtime_config.services.get("app").expect("app service");
    assert_eq!(app_service.cap_add, Some(vec!["SYS_PTRACE".to_string()]));
    assert_eq!(
        app_service.security_opt,
        Some(vec!["seccomp=unconfined".to_string()])
    );
    assert_eq!(app_service.privileged, Some(true));
    assert!(app_service.entrypoint.is_none());

    let labels = app_service.labels.as_ref().unwrap();
    assert_eq!(
        labels.get("devcontainer.local_folder").unwrap(),
        "/path/to/local/project"
    );
    assert_eq!(
        labels.get("devcontainer.config_file").unwrap(),
        "/path/to/local/project/.devcontainer/devcontainer.json"
    );

    let metadata_json = labels.get("devcontainer.metadata").unwrap();
    let metadata: Vec<serde_json_lenient::Value> =
        serde_json_lenient::from_str(metadata_json).unwrap();
    assert!(metadata.len() >= 2);
    assert_eq!(metadata[0]["remoteUser"], "vscode");
    let has_dind_feature = metadata.iter().any(|e| {
        e.get("id").and_then(|v| v.as_str())
            == Some("ghcr.io/devcontainers/features/docker-in-docker:2")
    });
    assert!(
        has_dind_feature,
        "metadata should include docker-in-docker feature entry"
    );
    let has_forward_ports = metadata.iter().any(|e| e.get("forwardPorts").is_some());
    assert!(
        has_forward_ports,
        "metadata should include devcontainer.json config entry with forwardPorts"
    );

    assert_eq!(app_service.volumes.len(), 1);
    assert_eq!(app_service.volumes[0].target, "/var/lib/docker");

    let db_service = runtime_config.services.get("db").expect("db service");
    assert_eq!(db_service.ports.len(), 3);

    assert!(
        runtime_config
            .volumes
            .contains_key("dind-var-lib-docker-42dad4b4ca7b8ced")
    )
}

#[gpui::test]
async fn test_compose_build_includes_primary_service_when_run_services_excludes_it(
    cx: &mut TestAppContext,
) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    // `app` (the primary `service`) is intentionally left out of `runServices`;
    // the spec still implies it, so its features image must still be built.
    let given_devcontainer_contents = r#"
            {
              "features": {
                "ghcr.io/devcontainers/features/aws-cli:1": {},
                "ghcr.io/devcontainers/features/docker-in-docker:2": {},
              },
              "name": "Rust and PostgreSQL",
              "dockerComposeFile": "docker-compose.yml",
              "service": "app",
              "runServices": ["db"],
              "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}"
            }
            "#;
    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose.yml"),
            r#"
volumes:
    postgres-data:

services:
    app:
        build:
            context: .
            dockerfile: Dockerfile
        volumes:
            - ../..:/workspaces:cached
        command: sleep infinity
        network_mode: service:db

    db:
        image: postgres:14.1
        restart: unless-stopped
        volumes:
            - postgres-data:/var/lib/postgresql/data
                    "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm
RUN apt-get update
                "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let recorded = test_dependencies.docker.recorded_compose_build_services();
    let build_services = recorded
        .iter()
        .find_map(|services| services.clone())
        .expect("docker_compose_build should have been invoked with a service list");

    assert!(
        build_services.iter().any(|s| s == "app"),
        "compose build must include the primary service `app` even when \
             runServices omits it; got {build_services:?}"
    );
    assert_eq!(
        build_services.iter().filter(|s| *s == "app").count(),
        1,
        "primary service `app` must appear exactly once (de-duplicated); \
             got {build_services:?}"
    );

    // The implied-primary rule applies to `up -d` too, not just the build.
    let docker_commands = test_dependencies
        .command_runner
        .commands_by_program("docker");
    let compose_up = docker_commands
        .iter()
        .find(|c| {
            c.args.first().map(String::as_str) == Some("compose")
                && c.args.iter().any(|a| a == "up")
        })
        .expect("docker compose up command recorded");
    let up_index = compose_up
        .args
        .iter()
        .position(|a| a == "up")
        .expect("up token present");
    let up_service_args = &compose_up.args[up_index + 2..];
    assert!(
        up_service_args.iter().any(|s| s == "app"),
        "compose up must start the primary service `app` even when \
             runServices omits it; got {:?}",
        compose_up.args
    );
    assert_eq!(
        up_service_args.iter().filter(|s| *s == "app").count(),
        1,
        "primary service `app` must appear exactly once in the up service \
             args (de-duplicated); got {:?}",
        compose_up.args
    );
}

#[test]
fn derive_project_name_env_wins_over_everything() {
    // CLI precedence rule 1: `COMPOSE_PROJECT_NAME` env var short-circuits
    // every later source (.env, compose name:, basename fallback).
    use crate::devcontainer_manifest::derive_project_name;

    let env = HashMap::from([("COMPOSE_PROJECT_NAME".to_string(), "from_env".to_string())]);
    let got = derive_project_name(
        &env,
        Some("COMPOSE_PROJECT_NAME=from_dotenv\n"),
        Some("from_compose_name"),
        true,
        Some(Path::new(
            "/path/to/local/project/.devcontainer/docker-compose.yml",
        )),
        Path::new("/path/to/local/project"),
        "project",
    );
    assert_eq!(got, "from_env");
}

#[test]
fn derive_project_name_dotenv_wins_over_compose_and_fallback() {
    // CLI precedence rule 2: when no env var is set, the workspace .env's
    // `COMPOSE_PROJECT_NAME=` line wins over the compose config's `name:`
    // field and the basename fallback.
    use crate::devcontainer_manifest::derive_project_name;

    let got = derive_project_name(
        &HashMap::new(),
        Some("# comment\nCOMPOSE_PROJECT_NAME=from_dotenv\n"),
        Some("from_compose_name"),
        true,
        Some(Path::new(
            "/path/to/local/project/.devcontainer/docker-compose.yml",
        )),
        Path::new("/path/to/local/project"),
        "project",
    );
    assert_eq!(got, "from_dotenv");
}

#[test]
fn derive_project_name_compose_name_wins_over_fallback() {
    // CLI precedence rule 3: when neither env nor .env provide a name,
    // the merged compose config's top-level `name:` field takes precedence
    // over the basename fallback. Also covers sanitization (spaces
    // stripped, uppercase lowercased).
    use crate::devcontainer_manifest::derive_project_name;

    let got = derive_project_name(
        &HashMap::new(),
        None,
        Some("My Compose Project"),
        true,
        Some(Path::new(
            "/path/to/local/project/.devcontainer/docker-compose.yml",
        )),
        Path::new("/path/to/local/project"),
        "project",
    );
    assert_eq!(got, "mycomposeproject");
}

#[test]
fn derive_project_name_skips_compose_name_when_not_explicitly_declared() {
    // CLI precedence rule 3 edge case: `docker compose config` injects a
    // default `name: devcontainer` into the merged output whenever no
    // compose fragment declared one. `@devcontainers/cli` ignores that
    // default by tracking per-fragment whether `name:` was declared and
    // skipping rule 3 if none was. The caller conveys that signal via
    // `compose_name_explicitly_declared`; when it's `false`, even a
    // non-empty `compose_config_name` must be skipped so rule 4 applies.
    use crate::devcontainer_manifest::derive_project_name;

    let got = derive_project_name(
        &HashMap::new(),
        None,
        Some("devcontainer"),
        false,
        Some(Path::new(
            "/path/to/myworkspace/.devcontainer/docker-compose.yml",
        )),
        Path::new("/path/to/myworkspace"),
        "myworkspace",
    );
    assert_eq!(got, "myworkspace_devcontainer");
}

#[test]
fn derive_project_name_omits_suffix_when_compose_file_outside_devcontainer_dir() {
    // CLI precedence rule 4: when falling back to the first compose file's
    // directory basename, the `_devcontainer` suffix is only appended when
    // that directory IS `<config>/.devcontainer`. A compose file at the
    // workspace root (as `"dockerComposeFile": "../docker-compose.yml"`
    // produces) must derive to the plain dir basename, not
    // `project_devcontainer` – otherwise Zed diverges from the CLI.
    use crate::devcontainer_manifest::derive_project_name;

    let got = derive_project_name(
        &HashMap::new(),
        None,
        None,
        false,
        Some(Path::new("/path/to/local/project/docker-compose.yml")),
        Path::new("/path/to/local/project"),
        "project",
    );
    assert_eq!(got, "project");
}

#[test]
fn derive_project_name_handles_resolved_paths_from_docker_compose_manifest() {
    // `docker_compose_manifest()` normalizes compose file paths upfront
    // (resolving `..` components from raw `dockerComposeFile` entries like
    // `"subdir/../docker-compose.yml"`) before populating
    // `DockerComposeResources.files`. This test pins the resulting
    // rule-4/rule-5 behavior on those normalized paths: a file
    // semantically under `<workspace>/.devcontainer` takes rule 4, and
    // one that resolves outside it takes rule 5.
    use crate::devcontainer_manifest::derive_project_name;

    // Normalized equivalent of `.devcontainer/subdir/../docker-compose.yml`:
    // rule 4 applies → `${ws}_devcontainer`.
    let got_under = derive_project_name(
        &HashMap::new(),
        None,
        None,
        false,
        Some(Path::new(
            "/path/to/local/project/.devcontainer/docker-compose.yml",
        )),
        Path::new("/path/to/local/project"),
        "project",
    );
    assert_eq!(got_under, "project_devcontainer");

    // Normalized equivalent of `.devcontainer/../docker-compose.yml`:
    // the file sits at the workspace root, so rule 5 applies – plain
    // basename of the parent dir, no suffix.
    let got_escaped = derive_project_name(
        &HashMap::new(),
        None,
        None,
        false,
        Some(Path::new("/path/to/local/project/docker-compose.yml")),
        Path::new("/path/to/local/project"),
        "project",
    );
    assert_eq!(got_escaped, "project");
}

#[test]
fn compose_fragment_declares_name_detects_top_level_name_key() {
    // Block-style top-level key – declared.
    use crate::devcontainer_manifest::compose_fragment_declares_name;

    assert!(compose_fragment_declares_name(
        "name: my-project\nservices:\n  app:\n    image: foo\n"
    ));
    // Indented `name:` belongs to a nested mapping (here a service) and
    // must NOT count as a top-level declaration.
    assert!(!compose_fragment_declares_name(
        "services:\n  app:\n    name: inner\n    image: foo\n"
    ));
    // Comment lines are ignored.
    assert!(!compose_fragment_declares_name(
        "# name: commented-out\nservices: {}\n"
    ));
    // Empty fragment – no declaration.
    assert!(!compose_fragment_declares_name(""));
    // Quoted key – still a top-level declaration. A line scanner that
    // looks for bare `name:` at column 0 would miss this.
    assert!(compose_fragment_declares_name(
        "\"name\": my-project\nservices: {}\n"
    ));
    // Flow-style root mapping – also a top-level declaration. Again a
    // line scanner keyed on block-style layout would miss it.
    assert!(compose_fragment_declares_name(
        "{name: my-project, services: {app: {image: foo}}}\n"
    ));
    // Unparsable fragment falls through to "not declared" (matches the
    // CLI's behavior on parse failure).
    assert!(!compose_fragment_declares_name(": : :\n- - -\n"));
}

#[test]
fn is_missing_file_error_only_accepts_notfound_and_isadirectory() {
    // Mirrors the CLI's narrow `ENOENT`/`EISDIR` swallow in
    // `getProjectName`'s `.env` read. Any other `io::Error` – permission
    // denied, I/O failure, `ENOTDIR`, etc. – must not be classified as
    // "missing" so callers surface the problem instead of silently
    // falling back to a non-canonical project name. Non-`io::Error`
    // anyhow errors must also not be classified as missing.
    use crate::devcontainer_manifest::is_missing_file_error;

    let notfound = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotFound));
    assert!(is_missing_file_error(&notfound));

    // EISDIR – `.env` exists as a directory; CLI swallows, so must we.
    let is_a_dir = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::IsADirectory));
    assert!(is_missing_file_error(&is_a_dir));

    // ENOTDIR – a path component isn't a directory; CLI does NOT
    // swallow this (its catch is narrow to ENOENT/EISDIR), so we must
    // propagate it as a real failure.
    let not_a_dir = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::NotADirectory));
    assert!(!is_missing_file_error(&not_a_dir));

    let permission_denied =
        anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
    assert!(!is_missing_file_error(&permission_denied));

    let other_io = anyhow::Error::new(std::io::Error::from(std::io::ErrorKind::Other));
    assert!(!is_missing_file_error(&other_io));

    let non_io: anyhow::Error = anyhow::anyhow!("something else");
    assert!(!is_missing_file_error(&non_io));
}

#[test]
fn sanitize_compose_project_name_matches_cli_rules() {
    use crate::devcontainer_manifest::sanitize_compose_project_name;

    // Plain lowercase alnum passes through.
    assert_eq!(
        sanitize_compose_project_name("project_devcontainer"),
        "project_devcontainer"
    );
    // Hyphens survive (unlike safe_id_lower which would replace them with _).
    assert_eq!(
        sanitize_compose_project_name("devcontainer-compose-test_devcontainer"),
        "devcontainer-compose-test_devcontainer"
    );
    // Uppercase letters are lowercased.
    assert_eq!(
        sanitize_compose_project_name("Makermint-Studio_devcontainer"),
        "makermint-studio_devcontainer"
    );
    // Characters outside [-_a-z0-9] are stripped.
    assert_eq!(
        sanitize_compose_project_name("Rust & PostgreSQL_devcontainer"),
        "rustpostgresql_devcontainer"
    );
}

#[test]
fn test_resolve_compose_dockerfile() {
    let compose = Path::new("/project/.devcontainer/docker-compose.yml");

    // Bug case (#53473): context ".." with relative dockerfile
    assert_eq!(
        resolve_compose_dockerfile(compose, Some(".."), ".devcontainer/Dockerfile"),
        Some(PathBuf::from("/project/.devcontainer/Dockerfile")),
    );

    // Compose path containing ".." (as docker_compose_manifest() produces)
    assert_eq!(
        resolve_compose_dockerfile(
            Path::new("/project/.devcontainer/../docker-compose.yml"),
            Some("."),
            "docker/Dockerfile",
        ),
        Some(PathBuf::from("/project/docker/Dockerfile")),
    );

    // Absolute dockerfile returned as-is
    assert_eq!(
        resolve_compose_dockerfile(compose, Some("."), "/absolute/Dockerfile"),
        Some(PathBuf::from("/absolute/Dockerfile")),
    );

    // Absolute context used directly
    assert_eq!(
        resolve_compose_dockerfile(compose, Some("/abs/context"), "Dockerfile"),
        Some(PathBuf::from("/abs/context/Dockerfile")),
    );

    // No context defaults to compose file's directory
    assert_eq!(
        resolve_compose_dockerfile(compose, None, "Dockerfile"),
        Some(PathBuf::from("/project/.devcontainer/Dockerfile")),
    );
}

#[gpui::test]
async fn test_dockerfile_location_with_compose_context_parent(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();

    let given_devcontainer_contents = r#"
            {
              "name": "Test",
              "dockerComposeFile": "docker-compose-context-parent.yml",
              "service": "app",
              "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}"
            }
            "#;
    let (_, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let expected = PathBuf::from(TEST_PROJECT_PATH)
        .join(".devcontainer")
        .join("Dockerfile");
    assert_eq!(
        devcontainer_manifest.dockerfile_location().await,
        Some(expected)
    );
}

#[gpui::test]
async fn test_spawns_devcontainer_with_docker_compose_and_no_update_uid(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
        // For format details, see https://aka.ms/devcontainer.json. For config options, see the
        // README at: https://github.com/devcontainers/templates/tree/main/src/rust-postgres
        {
          "features": {
            "ghcr.io/devcontainers/features/aws-cli:1": {},
            "ghcr.io/devcontainers/features/docker-in-docker:2": {},
          },
          "name": "Rust and PostgreSQL",
          "dockerComposeFile": "docker-compose.yml",
          "service": "app",
          "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}",

          // Features to add to the dev container. More info: https://containers.dev/features.
          // "features": {},

          // Use 'forwardPorts' to make a list of ports inside the container available locally.
          "forwardPorts": [
            8083,
            "db:5432",
            "db:1234",
          ],
          "updateRemoteUserUID": false,
          "appPort": "8084",

          // Use 'postCreateCommand' to run commands after the container is created.
          // "postCreateCommand": "rustc --version",

          // Configure tool-specific properties.
          // "customizations": {},

          // Uncomment to connect as root instead. More info: https://aka.ms/dev-containers-non-root.
          // "remoteUser": "root"
        }
        "#;
    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
    .fs
    .atomic_write(
        PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose.yml"),
        r#"
version: '3.8'

volumes:
postgres-data:

services:
app:
    build:
        context: .
        dockerfile: Dockerfile
    env_file:
        # Ensure that the variables in .env match the same variables in devcontainer.json
        - .env

    volumes:
        - ../..:/workspaces:cached

    # Overrides default command so things don't shut down after the process ends.
    command: sleep infinity

    # Runs app on the same network as the database container, allows "forwardPorts" in devcontainer.json function.
    network_mode: service:db

    # Use "forwardPorts" in **devcontainer.json** to forward an app port locally.
    # (Adding the "ports" property to this file will not forward from a Codespace.)

db:
    image: postgres:14.1
    restart: unless-stopped
    volumes:
        - postgres-data:/var/lib/postgresql/data
    env_file:
        # Ensure that the variables in .env match the same variables in devcontainer.json
        - .env

    # Add "forwardPorts": ["5432"] to **devcontainer.json** to forward PostgreSQL locally.
    # (Adding the "ports" property to this file will not forward from a Codespace.)
                "#.trim().to_string(),
    )
    .await
    .unwrap();

    test_dependencies.fs.atomic_write(
    PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
    r#"
FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm

# Include lld linker to improve build times either by using environment variable
# RUSTFLAGS="-C link-arg=-fuse-ld=lld" or with Cargo's configuration file (i.e see .cargo/config.toml).
RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
&& apt-get -y install clang lld \
&& apt-get autoremove -y && apt-get clean -y
        "#.trim().to_string()).await.unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let files = test_dependencies.fs.files();
    let feature_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "Dockerfile.extended")
        })
        .expect("to be found");
    let feature_dockerfile = test_dependencies.fs.load(feature_dockerfile).await.unwrap();
    assert_eq!(
        &feature_dockerfile,
        r#"ARG _DEV_CONTAINERS_BASE_IMAGE=placeholder

FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm AS dev_container_auto_added_stage_label

# Include lld linker to improve build times either by using environment variable
# RUSTFLAGS="-C link-arg=-fuse-ld=lld" or with Cargo's configuration file (i.e see .cargo/config.toml).
RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
&& apt-get -y install clang lld \
&& apt-get autoremove -y && apt-get clean -y

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_feature_content_normalize
USER root
COPY --from=dev_containers_feature_content_source ./devcontainer-features.builtin.env /tmp/build-features/
RUN chmod -R 0755 /tmp/build-features/

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_target_stage

USER root

RUN mkdir -p /tmp/dev-container-features
COPY --from=dev_containers_feature_content_normalize /tmp/build-features/ /tmp/dev-container-features

RUN \
echo "_CONTAINER_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'root' || grep -E '^root|^[^:]*:[^:]*:root:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env && \
echo "_REMOTE_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'vscode' || grep -E '^vscode|^[^:]*:[^:]*:vscode:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env


RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./aws-cli_0,target=/tmp/build-features-src/aws-cli_0 \
cp -ar /tmp/build-features-src/aws-cli_0 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/aws-cli_0 \
&& cd /tmp/dev-container-features/aws-cli_0 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/aws-cli_0

RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./docker-in-docker_1,target=/tmp/build-features-src/docker-in-docker_1 \
cp -ar /tmp/build-features-src/docker-in-docker_1 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/docker-in-docker_1 \
&& cd /tmp/dev-container-features/docker-in-docker_1 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/docker-in-docker_1


ARG _DEV_CONTAINERS_IMAGE_USER=root
USER $_DEV_CONTAINERS_IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true


ENV DOCKER_BUILDKIT=1
"#
    );
}

#[gpui::test]
async fn test_spawns_only_requested_compose_services(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
        {
          "name": "Devcontainer and PostgreSQL",
          "dockerComposeFile": "docker-compose.yml",
          "service": "devcontainer",
          "runServices": ["devcontainer", "db"],
          "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}",
          "updateRemoteUserUID": false
        }
        "#;
    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose.yml"),
            r#"
version: '3.8'

x-base: &base
  build:
    context: .
    dockerfile: Dockerfile
  env_file:
    - .env

volumes:
  postgres-data:

services:
  app:
    <<: *base
    ports:
      - "3000:3000"

  devcontainer:
    <<: *base
    ports:
      - "3000:3000"
    volumes:
      - ../..:/workspaces:cached

  db:
    image: postgres:14.1
    restart: unless-stopped
    volumes:
      - postgres-data:/var/lib/postgresql/data
    env_file:
      - .env
        "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm

RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
&& apt-get -y install clang lld \
&& apt-get autoremove -y && apt-get clean -y
        "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();
    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let docker_commands = test_dependencies
        .command_runner
        .commands_by_program("docker");
    let compose_up = docker_commands
        .iter()
        .find(|c| {
            c.args.first().map(String::as_str) == Some("compose")
                && c.args.iter().any(|a| a == "up")
        })
        .expect("docker compose up command recorded");
    assert!(
        compose_up.args.ends_with(&[
            "up".to_string(),
            "-d".to_string(),
            "devcontainer".to_string(),
            "db".to_string(),
        ]),
        "compose up should target only the requested service, got: {:?}",
        compose_up.args
    );
}

#[gpui::test]
async fn test_resumes_only_requested_compose_services_without_recreating(cx: &mut TestAppContext) {
    let devcontainer_contents = r#"
        {
          "dockerComposeFile": "docker-compose.yml",
          "service": "devcontainer",
          "runServices": ["devcontainer", "db"],
          "workspaceFolder": "/workspaces/project",
          "updateRemoteUserUID": false
        }
        "#;
    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose.yml"),
            indoc! {r#"
                    services:
                        app:
                            image: test_image:latest
                        devcontainer:
                            image: test_image:latest
                        db:
                            image: postgres:18.4
                "# }
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    assert!(
        devcontainer_manifest
            .check_for_existing_devcontainer()
            .await
            .unwrap()
            .is_some()
    );

    let command = test_dependencies
        .command_runner
        .commands_by_program("docker")
        .into_iter()
        .find(|command| {
            command.args.first().map(String::as_str) == Some("compose")
                && command.args.iter().any(|argument| argument == "up")
        })
        .expect("docker compose up command recorded");

    assert!(
        command.args.ends_with(&[
            "up".to_string(),
            "-d".to_string(),
            "--no-recreate".to_string(),
            "devcontainer".to_string(),
            "db".to_string(),
        ]),
        "compose resume should target requested services without recreating them, got: {:?}",
        command.args
    );
}

#[gpui::test]
async fn test_runs_initialize_command_before_restarting_container(cx: &mut TestAppContext) {
    let json = r#"{"image": "image", "initializeCommand": ["touch", "marker"]}"#;
    let (dependencies, mut manifest) = init_default_devcontainer_manifest(cx, json).await.unwrap();
    manifest.parse_nonremote_vars().unwrap();

    // `FakeDocker` fails every start, so `touch` is recorded only if it runs first.
    let result = manifest.check_for_existing_devcontainer().await;

    assert!(matches!(result, Err(DevContainerError::DockerNotAvailable)));
    let commands = dependencies.command_runner.commands_by_program("touch");
    assert_eq!(commands.len(), 1);
}

#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_spawns_devcontainer_with_docker_compose_and_podman(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
        // For format details, see https://aka.ms/devcontainer.json. For config options, see the
        // README at: https://github.com/devcontainers/templates/tree/main/src/rust-postgres
        {
          "features": {
            "ghcr.io/devcontainers/features/aws-cli:1": {},
            "ghcr.io/devcontainers/features/docker-in-docker:2": {},
          },
          "name": "Rust and PostgreSQL",
          "dockerComposeFile": "docker-compose.yml",
          "service": "app",
          "workspaceFolder": "/workspaces/${localWorkspaceFolderBasename}",

          // Features to add to the dev container. More info: https://containers.dev/features.
          // "features": {},

          // Use 'forwardPorts' to make a list of ports inside the container available locally.
          // "forwardPorts": [5432],

          // Use 'postCreateCommand' to run commands after the container is created.
          // "postCreateCommand": "rustc --version",

          // Configure tool-specific properties.
          // "customizations": {},

          // Uncomment to connect as root instead. More info: https://aka.ms/dev-containers-non-root.
          // "remoteUser": "root"
        }
        "#;
    let mut fake_docker = FakeDocker::new();
    fake_docker.set_podman(true);
    let (test_dependencies, mut devcontainer_manifest) = init_devcontainer_manifest(
        cx,
        FakeFs::new(cx.executor()),
        fake_http_client(),
        Arc::new(fake_docker),
        Arc::new(TestCommandRunner::new()),
        HashMap::new(),
        given_devcontainer_contents,
    )
    .await
    .unwrap();

    test_dependencies
    .fs
    .atomic_write(
        PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose.yml"),
        r#"
version: '3.8'

volumes:
postgres-data:

services:
app:
build:
    context: .
    dockerfile: Dockerfile
env_file:
    # Ensure that the variables in .env match the same variables in devcontainer.json
    - .env

volumes:
    - ../..:/workspaces:cached

# Overrides default command so things don't shut down after the process ends.
command: sleep infinity

# Runs app on the same network as the database container, allows "forwardPorts" in devcontainer.json function.
network_mode: service:db

# Use "forwardPorts" in **devcontainer.json** to forward an app port locally.
# (Adding the "ports" property to this file will not forward from a Codespace.)

db:
image: postgres:14.1
restart: unless-stopped
volumes:
    - postgres-data:/var/lib/postgresql/data
env_file:
    # Ensure that the variables in .env match the same variables in devcontainer.json
    - .env

# Add "forwardPorts": ["5432"] to **devcontainer.json** to forward PostgreSQL locally.
# (Adding the "ports" property to this file will not forward from a Codespace.)
                "#.trim().to_string(),
    )
    .await
    .unwrap();

    test_dependencies.fs.atomic_write(
    PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
    r#"
FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm

# Include lld linker to improve build times either by using environment variable
# RUSTFLAGS="-C link-arg=-fuse-ld=lld" or with Cargo's configuration file (i.e see .cargo/config.toml).
RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
&& apt-get -y install clang lld \
&& apt-get autoremove -y && apt-get clean -y
        "#.trim().to_string()).await.unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let files = test_dependencies.fs.files();

    let feature_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "Dockerfile.extended")
        })
        .expect("to be found");
    let feature_dockerfile = test_dependencies.fs.load(feature_dockerfile).await.unwrap();
    assert_eq!(
        &feature_dockerfile,
        r#"ARG _DEV_CONTAINERS_BASE_IMAGE=placeholder

FROM mcr.microsoft.com/devcontainers/rust:2-1-bookworm AS dev_container_auto_added_stage_label

# Include lld linker to improve build times either by using environment variable
# RUSTFLAGS="-C link-arg=-fuse-ld=lld" or with Cargo's configuration file (i.e see .cargo/config.toml).
RUN apt-get update && export DEBIAN_FRONTEND=noninteractive \
&& apt-get -y install clang lld \
&& apt-get autoremove -y && apt-get clean -y

FROM dev_container_feature_content_temp as dev_containers_feature_content_source

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_feature_content_normalize
USER root
COPY --from=dev_containers_feature_content_source /tmp/build-features/devcontainer-features.builtin.env /tmp/build-features/
RUN chmod -R 0755 /tmp/build-features/

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_target_stage

USER root

RUN mkdir -p /tmp/dev-container-features
COPY --from=dev_containers_feature_content_normalize /tmp/build-features/ /tmp/dev-container-features

RUN \
echo "_CONTAINER_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'root' || grep -E '^root|^[^:]*:[^:]*:root:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env && \
echo "_REMOTE_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'vscode' || grep -E '^vscode|^[^:]*:[^:]*:vscode:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env


COPY --chown=root:root --from=dev_containers_feature_content_source /tmp/build-features/aws-cli_0 /tmp/dev-container-features/aws-cli_0
RUN chmod -R 0755 /tmp/dev-container-features/aws-cli_0 \
&& cd /tmp/dev-container-features/aws-cli_0 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh

COPY --chown=root:root --from=dev_containers_feature_content_source /tmp/build-features/docker-in-docker_1 /tmp/dev-container-features/docker-in-docker_1
RUN chmod -R 0755 /tmp/dev-container-features/docker-in-docker_1 \
&& cd /tmp/dev-container-features/docker-in-docker_1 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh


ARG _DEV_CONTAINERS_IMAGE_USER=root
USER $_DEV_CONTAINERS_IMAGE_USER
"#
    );

    let uid_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "updateUID.Dockerfile")
        })
        .expect("to be found");
    let uid_dockerfile = test_dependencies.fs.load(uid_dockerfile).await.unwrap();

    assert_eq!(
        &uid_dockerfile,
        r#"ARG BASE_IMAGE
FROM $BASE_IMAGE

USER root

ARG REMOTE_USER
ARG NEW_UID
ARG NEW_GID
SHELL ["/bin/sh", "-c"]
RUN eval $(sed -n "s/${REMOTE_USER}:[^:]*:\([^:]*\):\([^:]*\):[^:]*:\([^:]*\).*/OLD_UID=\1;OLD_GID=\2;HOME_FOLDER=\3/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_UID}:.*/EXISTING_USER=\1/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_GID}:.*/EXISTING_GROUP=\1/p" /etc/group); \
	if [ -z "$OLD_UID" ]; then \
		echo "Remote user not found in /etc/passwd ($REMOTE_USER)."; \
	elif [ "$OLD_UID" = "$NEW_UID" -a "$OLD_GID" = "$NEW_GID" ]; then \
		echo "UIDs and GIDs are the same ($NEW_UID:$NEW_GID)."; \
	elif [ "$OLD_UID" != "$NEW_UID" -a -n "$EXISTING_USER" ]; then \
		echo "User with UID exists ($EXISTING_USER=$NEW_UID)."; \
	else \
		if [ "$OLD_GID" != "$NEW_GID" -a -n "$EXISTING_GROUP" ]; then \
			FREE_GID=65532; \
			while grep -q ":[^:]*:${FREE_GID}:" /etc/group; do FREE_GID=$((FREE_GID - 1)); done; \
			echo "Reassigning group $EXISTING_GROUP from GID $NEW_GID to $FREE_GID."; \
			sed -i -e "s/\(${EXISTING_GROUP}:[^:]*:\)${NEW_GID}:/\1${FREE_GID}:/" /etc/group; \
		fi; \
		echo "Updating UID:GID from $OLD_UID:$OLD_GID to $NEW_UID:$NEW_GID."; \
		sed -i -e "s/\(${REMOTE_USER}:[^:]*:\)[^:]*:[^:]*/\1${NEW_UID}:${NEW_GID}/" /etc/passwd; \
		if [ "$OLD_GID" != "$NEW_GID" ]; then \
			sed -i -e "s/\([^:]*:[^:]*:\)${OLD_GID}:/\1${NEW_GID}:/" /etc/group; \
		fi; \
		chown -R $NEW_UID:$NEW_GID $HOME_FOLDER; \
	fi;

ARG IMAGE_USER
USER $IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true


ENV DOCKER_BUILDKIT=1
"#
    );
}

#[gpui::test]
async fn test_spawns_devcontainer_with_dockerfile_and_no_update_uid(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            /*---------------------------------------------------------------------------------------------
             *  Copyright (c) Microsoft Corporation. All rights reserved.
             *  Licensed under the MIT License. See License.txt in the project root for license information.
             *--------------------------------------------------------------------------------------------*/
            {
              "name": "cli-${devcontainerId}",
              // "image": "mcr.microsoft.com/devcontainers/typescript-node:16-bullseye",
              "build": {
                "dockerfile": "Dockerfile",
                "args": {
                  "VARIANT": "18-bookworm",
                  "FOO": "bar",
                },
                "target": "development",
              },
              "workspaceMount": "source=${localWorkspaceFolder},target=${containerWorkspaceFolder},type=bind,consistency=cached",
              "workspaceFolder": "/workspace2",
              "mounts": [
                // Keep command history across instances
                "source=dev-containers-cli-bashhistory,target=/home/node/commandhistory",
              ],

              "forwardPorts": [
                8082,
                8083,
              ],
              "appPort": "8084",
              "updateRemoteUserUID": false,

              "containerEnv": {
                "VARIABLE_VALUE": "value",
              },

              "initializeCommand": "touch IAM.md",

              "onCreateCommand": "echo 'onCreateCommand' >> ON_CREATE_COMMAND.md",

              "updateContentCommand": "echo 'updateContentCommand' >> UPDATE_CONTENT_COMMAND.md",

              "postCreateCommand": {
                "yarn": "yarn install",
                "debug": "echo 'postStartCommand' >> POST_START_COMMAND.md",
              },

              "postStartCommand": "echo 'postStartCommand' >> POST_START_COMMAND.md",

              "postAttachCommand": "echo 'postAttachCommand' >> POST_ATTACH_COMMAND.md",

              "remoteUser": "node",

              "remoteEnv": {
                "PATH": "${containerEnv:PATH}:/some/other/path",
                "OTHER_ENV": "other_env_value"
              },

              "features": {
                "ghcr.io/devcontainers/features/docker-in-docker:2": {
                  "moby": false,
                },
                "ghcr.io/devcontainers/features/go:1": {},
              },

              "customizations": {
                "vscode": {
                  "extensions": [
                    "dbaeumer.vscode-eslint",
                    "GitHub.vscode-pull-request-github",
                  ],
                },
                "zed": {
                  "extensions": ["vue", "ruby"],
                },
                "codespaces": {
                  "repositories": {
                    "devcontainers/features": {
                      "permissions": {
                        "contents": "write",
                        "workflows": "write",
                      },
                    },
                  },
                },
              },
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
#  Copyright (c) Microsoft Corporation. All rights reserved.
#  Licensed under the MIT License. See License.txt in the project root for license information.
ARG VARIANT="16-bullseye"
FROM mcr.microsoft.com/devcontainers/typescript-node:latest as predev
FROM mcr.microsoft.com/devcontainers/typescript-node:1-${VARIANT} as development

RUN mkdir -p /workspaces && chown node:node /workspaces

ARG USERNAME=node
USER $USERNAME

# Save command line history
RUN echo "export HISTFILE=/home/$USERNAME/commandhistory/.bash_history" >> "/home/$USERNAME/.bashrc" \
&& echo "export PROMPT_COMMAND='history -a'" >> "/home/$USERNAME/.bashrc" \
&& mkdir -p /home/$USERNAME/commandhistory \
&& touch /home/$USERNAME/commandhistory/.bash_history \
&& chown -R $USERNAME /home/$USERNAME/commandhistory
                    "#.trim().to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    assert_eq!(
        devcontainer_up.extension_ids,
        vec!["vue".to_string(), "ruby".to_string()]
    );

    let files = test_dependencies.fs.files();
    let feature_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "Dockerfile.extended")
        })
        .expect("to be found");
    let feature_dockerfile = test_dependencies.fs.load(feature_dockerfile).await.unwrap();
    assert_eq!(
        &feature_dockerfile,
        r#"ARG _DEV_CONTAINERS_BASE_IMAGE=placeholder

#  Copyright (c) Microsoft Corporation. All rights reserved.
#  Licensed under the MIT License. See License.txt in the project root for license information.
ARG VARIANT="16-bullseye"
FROM mcr.microsoft.com/devcontainers/typescript-node:latest as predev
FROM mcr.microsoft.com/devcontainers/typescript-node:1-${VARIANT} as development

RUN mkdir -p /workspaces && chown node:node /workspaces

ARG USERNAME=node
USER $USERNAME

# Save command line history
RUN echo "export HISTFILE=/home/$USERNAME/commandhistory/.bash_history" >> "/home/$USERNAME/.bashrc" \
&& echo "export PROMPT_COMMAND='history -a'" >> "/home/$USERNAME/.bashrc" \
&& mkdir -p /home/$USERNAME/commandhistory \
&& touch /home/$USERNAME/commandhistory/.bash_history \
&& chown -R $USERNAME /home/$USERNAME/commandhistory
FROM development AS dev_container_auto_added_stage_label

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_feature_content_normalize
USER root
COPY --from=dev_containers_feature_content_source ./devcontainer-features.builtin.env /tmp/build-features/
RUN chmod -R 0755 /tmp/build-features/

FROM $_DEV_CONTAINERS_BASE_IMAGE AS dev_containers_target_stage

USER root

RUN mkdir -p /tmp/dev-container-features
COPY --from=dev_containers_feature_content_normalize /tmp/build-features/ /tmp/dev-container-features

RUN \
echo "_CONTAINER_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'root' || grep -E '^root|^[^:]*:[^:]*:root:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env && \
echo "_REMOTE_USER_HOME=$( (command -v getent >/dev/null 2>&1 && getent passwd 'node' || grep -E '^node|^[^:]*:[^:]*:node:' /etc/passwd || true) | cut -d: -f6)" >> /tmp/dev-container-features/devcontainer-features.builtin.env


RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./docker-in-docker_0,target=/tmp/build-features-src/docker-in-docker_0 \
cp -ar /tmp/build-features-src/docker-in-docker_0 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/docker-in-docker_0 \
&& cd /tmp/dev-container-features/docker-in-docker_0 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/docker-in-docker_0

RUN --mount=type=bind,from=dev_containers_feature_content_source,source=./go_1,target=/tmp/build-features-src/go_1 \
cp -ar /tmp/build-features-src/go_1 /tmp/dev-container-features \
&& chmod -R 0755 /tmp/dev-container-features/go_1 \
&& cd /tmp/dev-container-features/go_1 \
&& chmod +x ./devcontainer-features-install.sh \
&& ./devcontainer-features-install.sh \
&& rm -rf /tmp/dev-container-features/go_1


ARG _DEV_CONTAINERS_IMAGE_USER=root
USER $_DEV_CONTAINERS_IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true

ENV DOCKER_BUILDKIT=1

ENV GOPATH=/go
ENV GOROOT=/usr/local/go
ENV PATH=/usr/local/go/bin:/go/bin:${PATH}
ENV VARIABLE_VALUE=value
"#
    );

    let golang_install_wrapper = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "devcontainer-features-install.sh")
                && f.to_str().is_some_and(|s| s.contains("go_"))
        })
        .expect("to be found");
    let golang_install_wrapper = test_dependencies
        .fs
        .load(golang_install_wrapper)
        .await
        .unwrap();
    assert_eq!(
        &golang_install_wrapper,
        r#"#!/bin/sh
set -e

on_exit () {
    [ $? -eq 0 ] && exit
    echo 'ERROR: Feature "go" (ghcr.io/devcontainers/features/go:1) failed to install!'
}

trap on_exit EXIT

echo ===========================================================================
echo 'Feature       : go'
echo 'Id            : ghcr.io/devcontainers/features/go:1'
echo 'Options       :'
echo '    GOLANGCILINTVERSION=latest
    VERSION=latest'
echo ===========================================================================

set -a
. ../devcontainer-features.builtin.env
. ./devcontainer-features.env
set +a

chmod +x ./install.sh
./install.sh
"#
    );

    let docker_commands = test_dependencies
        .command_runner
        .commands_by_program("docker");

    let docker_run_command = docker_commands
        .iter()
        .find(|c| c.args.get(0).is_some_and(|a| a == "run"));

    assert!(docker_run_command.is_some());

    let docker_exec_commands = test_dependencies
        .docker
        .exec_commands_recorded
        .lock()
        .unwrap();

    assert!(docker_exec_commands.iter().all(|exec| {
        exec.env
            == HashMap::from([
                ("OTHER_ENV".to_string(), "other_env_value".to_string()),
                (
                    "PATH".to_string(),
                    "/initial/path:/some/other/path".to_string(),
                ),
            ])
    }))
}

#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_spawns_devcontainer_with_local_feature(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-local-feature-test",
              "image": "test_image:latest",
              "features": {
                "./lsp-devtools": {
                  "version": "0.1.0"
                }
              }
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .insert_tree(
            format!("{TEST_PROJECT_PATH}/.devcontainer/lsp-devtools"),
            serde_json::json!({
                "devcontainer-feature.json": r#"{
                        "id": "lsp-devtools",
                        "version": "0.1.0",
                        "name": "LSP Devtools",
                        "options": {
                            "version": {
                                "type": "string",
                                "default": "latest"
                            }
                        }
                    }"#,
                "install.sh": "#!/bin/sh\nset -e\necho 'Installing lsp-devtools'",
            }),
        )
        .await;

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let files = test_dependencies.fs.files();

    let feature_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "Dockerfile.extended")
        })
        .expect("Dockerfile.extended should be generated");
    let feature_dockerfile = test_dependencies.fs.load(feature_dockerfile).await.unwrap();

    assert!(
        feature_dockerfile.contains("lsp-devtools_0"),
        "Dockerfile.extended should reference the local feature. Got:\n{}",
        feature_dockerfile
    );

    let install_wrapper = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "devcontainer-features-install.sh")
                && f.to_str().is_some_and(|s| s.contains("/lsp-devtools_"))
        })
        .expect("Install wrapper should be generated for local feature");
    let install_wrapper = test_dependencies.fs.load(install_wrapper).await.unwrap();
    assert!(
        install_wrapper.contains("./lsp-devtools"),
        "Install wrapper should reference the local feature path. Got:\n{}",
        install_wrapper
    );

    let feature_env = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "devcontainer-features.env")
                && f.to_str().is_some_and(|s| s.contains("/lsp-devtools_"))
        })
        .expect("Feature env file should be generated for local feature");
    let feature_env = test_dependencies.fs.load(feature_env).await.unwrap();
    assert!(
        feature_env.contains("VERSION=0.1.0"),
        "Feature env should contain user-provided version override. Got:\n{}",
        feature_env
    );

    let install_sh = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "install.sh")
                && f.to_str().is_some_and(|s| s.contains("/lsp-devtools_"))
        })
        .expect("install.sh should be copied from the local feature directory");
    let install_sh = test_dependencies.fs.load(install_sh).await.unwrap();
    assert!(
        install_sh.contains("Installing lsp-devtools"),
        "install.sh should have the original content. Got:\n{}",
        install_sh
    );
}

#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_spawns_devcontainer_with_plain_image(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-${devcontainerId}",
              "image": "test_image:latest",
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let files = test_dependencies.fs.files();
    let uid_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "updateUID.Dockerfile")
        })
        .expect("to be found");
    let uid_dockerfile = test_dependencies.fs.load(uid_dockerfile).await.unwrap();

    assert_eq!(
        &uid_dockerfile,
        r#"ARG BASE_IMAGE
FROM $BASE_IMAGE

USER root

ARG REMOTE_USER
ARG NEW_UID
ARG NEW_GID
SHELL ["/bin/sh", "-c"]
RUN eval $(sed -n "s/${REMOTE_USER}:[^:]*:\([^:]*\):\([^:]*\):[^:]*:\([^:]*\).*/OLD_UID=\1;OLD_GID=\2;HOME_FOLDER=\3/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_UID}:.*/EXISTING_USER=\1/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_GID}:.*/EXISTING_GROUP=\1/p" /etc/group); \
	if [ -z "$OLD_UID" ]; then \
		echo "Remote user not found in /etc/passwd ($REMOTE_USER)."; \
	elif [ "$OLD_UID" = "$NEW_UID" -a "$OLD_GID" = "$NEW_GID" ]; then \
		echo "UIDs and GIDs are the same ($NEW_UID:$NEW_GID)."; \
	elif [ "$OLD_UID" != "$NEW_UID" -a -n "$EXISTING_USER" ]; then \
		echo "User with UID exists ($EXISTING_USER=$NEW_UID)."; \
	else \
		if [ "$OLD_GID" != "$NEW_GID" -a -n "$EXISTING_GROUP" ]; then \
			FREE_GID=65532; \
			while grep -q ":[^:]*:${FREE_GID}:" /etc/group; do FREE_GID=$((FREE_GID - 1)); done; \
			echo "Reassigning group $EXISTING_GROUP from GID $NEW_GID to $FREE_GID."; \
			sed -i -e "s/\(${EXISTING_GROUP}:[^:]*:\)${NEW_GID}:/\1${FREE_GID}:/" /etc/group; \
		fi; \
		echo "Updating UID:GID from $OLD_UID:$OLD_GID to $NEW_UID:$NEW_GID."; \
		sed -i -e "s/\(${REMOTE_USER}:[^:]*:\)[^:]*:[^:]*/\1${NEW_UID}:${NEW_GID}/" /etc/passwd; \
		if [ "$OLD_GID" != "$NEW_GID" ]; then \
			sed -i -e "s/\([^:]*:[^:]*:\)${OLD_GID}:/\1${NEW_GID}:/" /etc/group; \
		fi; \
		chown -R $NEW_UID:$NEW_GID $HOME_FOLDER; \
	fi;

ARG IMAGE_USER
USER $IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true
"#
    );
}

#[cfg(target_os = "windows")]
#[gpui::test]
async fn test_spawns_devcontainer_with_plain_image(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-${devcontainerId}",
              "image": "test_image:latest",
            }
            "#;

    let (_, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    assert_eq!(
        devcontainer_up.remote_workspace_folder,
        "/workspaces/project"
    );
}

#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn test_spawns_devcontainer_with_docker_compose_and_plain_image(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-${devcontainerId}",
              "dockerComposeFile": "docker-compose-plain.yml",
              "service": "app",
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/docker-compose-plain.yml"),
            r#"
services:
    app:
        image: test_image:latest
        command: sleep infinity
        volumes:
            - ..:/workspace:cached
                "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let _devcontainer_up = devcontainer_manifest.build_and_run().await.unwrap();

    let files = test_dependencies.fs.files();
    let uid_dockerfile = files
        .iter()
        .find(|f| {
            f.file_name()
                .is_some_and(|s| s.display().to_string() == "updateUID.Dockerfile")
        })
        .expect("to be found");
    let uid_dockerfile = test_dependencies.fs.load(uid_dockerfile).await.unwrap();

    assert_eq!(
        &uid_dockerfile,
        r#"ARG BASE_IMAGE
FROM $BASE_IMAGE

USER root

ARG REMOTE_USER
ARG NEW_UID
ARG NEW_GID
SHELL ["/bin/sh", "-c"]
RUN eval $(sed -n "s/${REMOTE_USER}:[^:]*:\([^:]*\):\([^:]*\):[^:]*:\([^:]*\).*/OLD_UID=\1;OLD_GID=\2;HOME_FOLDER=\3/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_UID}:.*/EXISTING_USER=\1/p" /etc/passwd); \
	eval $(sed -n "s/\([^:]*\):[^:]*:${NEW_GID}:.*/EXISTING_GROUP=\1/p" /etc/group); \
	if [ -z "$OLD_UID" ]; then \
		echo "Remote user not found in /etc/passwd ($REMOTE_USER)."; \
	elif [ "$OLD_UID" = "$NEW_UID" -a "$OLD_GID" = "$NEW_GID" ]; then \
		echo "UIDs and GIDs are the same ($NEW_UID:$NEW_GID)."; \
	elif [ "$OLD_UID" != "$NEW_UID" -a -n "$EXISTING_USER" ]; then \
		echo "User with UID exists ($EXISTING_USER=$NEW_UID)."; \
	else \
		if [ "$OLD_GID" != "$NEW_GID" -a -n "$EXISTING_GROUP" ]; then \
			FREE_GID=65532; \
			while grep -q ":[^:]*:${FREE_GID}:" /etc/group; do FREE_GID=$((FREE_GID - 1)); done; \
			echo "Reassigning group $EXISTING_GROUP from GID $NEW_GID to $FREE_GID."; \
			sed -i -e "s/\(${EXISTING_GROUP}:[^:]*:\)${NEW_GID}:/\1${FREE_GID}:/" /etc/group; \
		fi; \
		echo "Updating UID:GID from $OLD_UID:$OLD_GID to $NEW_UID:$NEW_GID."; \
		sed -i -e "s/\(${REMOTE_USER}:[^:]*:\)[^:]*:[^:]*/\1${NEW_UID}:${NEW_GID}/" /etc/passwd; \
		if [ "$OLD_GID" != "$NEW_GID" ]; then \
			sed -i -e "s/\([^:]*:[^:]*:\)${OLD_GID}:/\1${NEW_GID}:/" /etc/group; \
		fi; \
		chown -R $NEW_UID:$NEW_GID $HOME_FOLDER; \
	fi;

ARG IMAGE_USER
USER $IMAGE_USER

# Ensure that /etc/profile does not clobber the existing path
RUN sed -i -E 's/((^|\s)PATH=)([^\$]*)$/\1\${PATH:-\3}/g' /etc/profile || true
"#
    );
}

#[gpui::test]
async fn test_gets_base_image_from_dockerfile(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-${devcontainerId}",
              "build": {
                "dockerfile": "Dockerfile",
                "args": {
                    "VERSION": "1.22",
                }
              },
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
FROM dontgrabme as build_context
ARG VERSION=1.21
ARG REPOSITORY=mybuild
ARG REGISTRY=docker.io/stuff

ARG IMAGE=${REGISTRY}/${REPOSITORY}:${VERSION}

FROM ${IMAGE} AS devcontainer
                    "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let dockerfile_contents = devcontainer_manifest
        .expanded_dockerfile_content()
        .await
        .unwrap();
    let base_image = image_from_dockerfile(
        dockerfile_contents,
        &devcontainer_manifest
            .dev_container()
            .build
            .as_ref()
            .and_then(|b| b.target.clone()),
    )
    .unwrap();

    assert_eq!(base_image, "docker.io/stuff/mybuild:1.22".to_string());
}

#[gpui::test]
async fn test_gets_base_image_from_dockerfile_with_target_specified(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-${devcontainerId}",
              "build": {
                "dockerfile": "Dockerfile",
                "args": {
                    "VERSION": "1.22",
                },
                "target": "development"
              },
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
FROM dontgrabme as build_context
ARG VERSION=1.21
ARG REPOSITORY=mybuild
ARG REGISTRY=docker.io/stuff

ARG IMAGE=${REGISTRY}/${REPOSITORY}:${VERSION}
ARG DEV_IMAGE=${REGISTRY}/${REPOSITORY}:latest

FROM ${DEV_IMAGE} AS development
FROM ${IMAGE} AS production
                    "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let dockerfile_contents = devcontainer_manifest
        .expanded_dockerfile_content()
        .await
        .unwrap();
    let base_image = image_from_dockerfile(
        dockerfile_contents,
        &devcontainer_manifest
            .dev_container()
            .build
            .as_ref()
            .and_then(|b| b.target.clone()),
    )
    .unwrap();

    assert_eq!(base_image, "docker.io/stuff/mybuild:latest".to_string());
}

#[test]
fn test_image_from_dockerfile_resolves_one_hop_alias() {
    let dockerfile = "FROM ubuntu:24.04 AS base\nFROM base AS development".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("development".to_string())),
        Some("ubuntu:24.04".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_resolves_deep_alias_chain() {
    let dockerfile =
        "FROM ubuntu:24.04 AS base\nFROM base AS mid\nFROM mid AS development".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("development".to_string())),
        Some("ubuntu:24.04".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_no_target_resolves_alias() {
    let dockerfile = "FROM ubuntu:24.04 AS base\nFROM base".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &None),
        Some("ubuntu:24.04".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_stage_alias_shadows_external_image() {
    // The first `a` is an external image: stage `a` isn't defined yet.
    // Target `a` builds from stage `b`, whose base is that external `a`.
    let dockerfile = "FROM a AS b\nFROM b AS a".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("a".to_string())),
        Some("a".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_only_resolves_earlier_stages() {
    // The first `ubuntu` is the external image, not the later stage.
    let dockerfile = "FROM ubuntu AS build\nFROM debian AS ubuntu".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("build".to_string())),
        Some("ubuntu".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_skips_platform_flag() {
    let dockerfile =
        "FROM --platform=linux/amd64 ubuntu:24.04 AS base\nFROM base AS development".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("development".to_string())),
        Some("ubuntu:24.04".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_missing_target() {
    let dockerfile = "FROM ubuntu:24.04 AS base".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("nonexistent".to_string())),
        None
    );
}

#[test]
fn test_image_from_dockerfile_case_insensitive_alias() {
    let dockerfile = "FROM ubuntu:24.04 AS Base\nFROM Base AS Development".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("development".to_string())),
        Some("ubuntu:24.04".to_string())
    );
}

#[test]
fn test_image_from_dockerfile_scratch_base() {
    let dockerfile = "FROM scratch AS builder\nFROM builder AS final".to_string();
    assert_eq!(
        image_from_dockerfile(dockerfile, &Some("final".to_string())),
        Some("scratch".to_string())
    );
}

#[gpui::test]
async fn test_expands_args_in_dockerfile(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "cli-${devcontainerId}",
              "build": {
                "dockerfile": "Dockerfile",
                "args": {
                    "JSON_ARG": "some-value",
                    "ELIXIR_VERSION": "1.21",
                }
              },
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            r#"
ARG INVALID_FORWARD_REFERENCE=${OTP_VERSION}
ARG ELIXIR_VERSION=1.20.0-rc.4
ARG FOO=foo BAR=bar
ARG FOOBAR=${FOO}${BAR}
ARG OTP_VERSION=28.4.1
ARG DEBIAN_VERSION=trixie-20260316-slim
ARG IMAGE="docker.io/hexpm/elixir:${ELIXIR_VERSION}-erlang-${OTP_VERSION}-debian-${DEBIAN_VERSION}"
ARG NESTED_MAP="{"key1": "val1", "key2": "val2"}"
ARG WRAPPING_MAP={"nested_map": ${NESTED_MAP}}
ARG FROM_JSON=${JSON_ARG}

FROM ${IMAGE} AS devcontainer
                    "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let expanded_dockerfile = devcontainer_manifest
        .expanded_dockerfile_content()
        .await
        .unwrap();

    assert_eq!(
        &expanded_dockerfile,
        r#"
ARG INVALID_FORWARD_REFERENCE=${OTP_VERSION}
ARG ELIXIR_VERSION=1.20.0-rc.4
ARG FOO=foo BAR=bar
ARG FOOBAR=foobar
ARG OTP_VERSION=28.4.1
ARG DEBIAN_VERSION=trixie-20260316-slim
ARG IMAGE="docker.io/hexpm/elixir:1.21-erlang-28.4.1-debian-trixie-20260316-slim"
ARG NESTED_MAP="{"key1": "val1", "key2": "val2"}"
ARG WRAPPING_MAP={"nested_map": {"key1": "val1", "key2": "val2"}}
ARG FROM_JSON=some-value

FROM docker.io/hexpm/elixir:1.21-erlang-28.4.1-debian-trixie-20260316-slim AS devcontainer
            "#
        .trim()
    )
}

#[gpui::test]
async fn test_expands_compose_service_args_in_dockerfile(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();

    let given_devcontainer_contents = r#"
            {
              "dockerComposeFile": "docker-compose-with-args.yml",
              "service": "app",
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            "FROM ${BASE_IMAGE}\nUSER root\n".to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let expanded = devcontainer_manifest
        .expanded_dockerfile_content()
        .await
        .unwrap();

    assert_eq!(expanded, "FROM test_image:latest\nUSER root");

    let base_image =
        image_from_dockerfile(expanded, &None).expect("base image resolves from compose args");
    assert_eq!(base_image, "test_image:latest");
}

#[gpui::test]
async fn test_expands_bare_dollar_args_in_dockerfile(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "ruby-devcontainer",
              "build": {
                "dockerfile": "Dockerfile",
              },
            }
            "#;

    let (test_dependencies, mut devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    test_dependencies
        .fs
        .atomic_write(
            PathBuf::from(TEST_PROJECT_PATH).join(".devcontainer/Dockerfile"),
            // Mirrors real-world Dockerfiles that use bare $VAR instead of ${VAR}.
            // $RUBY_VERSION2 must not be partially replaced when expanding $RUBY_VERSION.
            r#"
ARG RUBY_VERSION=3.4.4
ARG RUBY_VERSION2=3.3.0
FROM ghcr.io/rails/devcontainer/images/ruby:$RUBY_VERSION
RUN echo $RUBY_VERSION2
                "#
            .trim()
            .to_string(),
        )
        .await
        .unwrap();

    devcontainer_manifest.parse_nonremote_vars().unwrap();

    let expanded = devcontainer_manifest
        .expanded_dockerfile_content()
        .await
        .unwrap();

    assert_eq!(
        expanded,
        "ARG RUBY_VERSION=3.4.4\nARG RUBY_VERSION2=3.3.0\nFROM ghcr.io/rails/devcontainer/images/ruby:3.4.4\nRUN echo 3.3.0"
    );
}

#[cfg(not(target_os = "windows"))]
#[gpui::test]
async fn check_for_existing_container_errors_when_multiple_match(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    let (test_dependencies, devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, r#"{"image": "image"}"#)
            .await
            .unwrap();
    test_dependencies
        .docker
        .set_duplicate_container_ids(vec!["abc123".to_string(), "def456".to_string()]);

    let result = devcontainer_manifest
        .check_for_existing_devcontainer()
        .await;

    let Err(DevContainerError::MultipleMatchingContainers(ids)) = result else {
        panic!("expected MultipleMatchingContainers, got {result:?}");
    };
    assert_eq!(ids, vec!["abc123".to_string(), "def456".to_string()]);
}

#[gpui::test]
async fn trim_non_alphanumeric_chars_from_image_tag(cx: &mut TestAppContext) {
    cx.executor().allow_parking();
    env_logger::try_init().ok();
    let given_devcontainer_contents = r#"
            {
              "name": "abcde test",
              "image": "test_image:latest",
            }
            "#;

    let (_, devcontainer_manifest) =
        init_default_devcontainer_manifest(cx, given_devcontainer_contents)
            .await
            .unwrap();

    let image_tag = devcontainer_manifest.generate_features_image_tag("Dockerfile".to_string());

    assert!(
        image_tag.starts_with("abcde-"),
        "expected prefix 'abcde-', got: {image_tag}"
    );
    assert!(
        image_tag.ends_with("-features"),
        "expected suffix '-features', got: {image_tag}"
    );
}

#[test]
fn test_aliases_dockerfile_with_pre_existing_aliases_for_build() {
    let dockerfile = "FROM ubuntu:24.04 AS base\nFROM base AS development";

    assert_eq!(
        dockerfile_inject_alias(dockerfile, "dev_container_auto_added_stage_label", None),
        "FROM ubuntu:24.04 AS base\nFROM base AS development\nFROM development AS dev_container_auto_added_stage_label"
    );
}

#[test]
fn test_aliases_dockerfile_with_no_aliases_for_build() {
    let dockerfile = "FROM --platform=linux/amd64 ubuntu:24.04\nRUN echo ok";

    assert_eq!(
        dockerfile_inject_alias(dockerfile, "dev_container_auto_added_stage_label", None),
        "FROM --platform=linux/amd64 ubuntu:24.04 AS dev_container_auto_added_stage_label\nRUN echo ok"
    );
}

#[test]
fn test_aliases_dockerfile_with_build_target_specified() {
    let dockerfile = "FROM ubuntu:24.04 AS development\nFROM ubuntu:22.04 AS production";

    assert_eq!(
        dockerfile_inject_alias(
            dockerfile,
            "dev_container_auto_added_stage_label",
            Some("development".to_string())
        ),
        "FROM ubuntu:24.04 AS development\nFROM ubuntu:22.04 AS production\nFROM development AS dev_container_auto_added_stage_label"
    );
}

#[test]
fn test_aliases_dockerfile_with_missing_build_target_is_unmodified() {
    let dockerfile = "FROM ubuntu:24.04 AS development";

    assert_eq!(
        dockerfile_inject_alias(
            dockerfile,
            "dev_container_auto_added_stage_label",
            Some("nonexistent".to_string())
        ),
        dockerfile
    );
}

#[test]
fn test_aliases_dockerfile_with_line_continuation_is_unmodified() {
    let dockerfile = "FROM ubuntu:24.04 \\\n    --platform=linux/amd64\nRUN echo ok";

    assert_eq!(
        dockerfile_inject_alias(dockerfile, "dev_container_auto_added_stage_label", None),
        dockerfile
    );
}

pub(crate) struct RecordedExecCommand {
    pub(crate) _container_id: String,
    pub(crate) _remote_folder: String,
    pub(crate) _user: String,
    pub(crate) env: HashMap<String, String>,
    pub(crate) _inner_command: Command,
}

pub(crate) struct FakeDocker {
    exec_commands_recorded: Mutex<Vec<RecordedExecCommand>>,
    podman: bool,
    has_buildx: bool,
    /// When `Some`, `find_process_by_filters` returns
    /// `MultipleMatchingContainers` with these IDs. Used to exercise the
    /// duplicate-container error path.
    duplicate_container_ids: Mutex<Option<Vec<String>>>,
    /// Records the `services` argument passed to each `docker_compose_build`
    /// call so tests can assert which services were built.
    compose_build_services: Mutex<Vec<Option<Vec<String>>>>,
}

impl FakeDocker {
    pub(crate) fn new() -> Self {
        Self {
            podman: false,
            has_buildx: true,
            exec_commands_recorded: Mutex::new(Vec::new()),
            duplicate_container_ids: Mutex::new(None),
            compose_build_services: Mutex::new(Vec::new()),
        }
    }

    fn recorded_compose_build_services(&self) -> Vec<Option<Vec<String>>> {
        self.compose_build_services
            .lock()
            .expect("should be available")
            .clone()
    }
    #[cfg(not(target_os = "windows"))]
    fn set_podman(&mut self, podman: bool) {
        self.podman = podman;
    }
    #[cfg(not(target_os = "windows"))]
    fn set_duplicate_container_ids(&self, ids: Vec<String>) {
        *self
            .duplicate_container_ids
            .lock()
            .expect("should be available") = Some(ids);
    }
}

#[async_trait]
impl DockerClient for FakeDocker {
    async fn inspect(&self, id: &String) -> Result<DockerInspect, DevContainerError> {
        if id == "mcr.microsoft.com/devcontainers/typescript-node:1-18-bookworm" {
            return Ok(DockerInspect {
                id: "sha256:610e6cfca95280188b021774f8cf69dd6f49bdb6eebc34c5ee2010f4d51cc104"
                    .to_string(),
                config: DockerInspectConfig {
                    labels: DockerConfigLabels {
                        metadata: Some(vec![HashMap::from([(
                            "remoteUser".to_string(),
                            Value::String("node".to_string()),
                        )])]),
                    },
                    env: Vec::new(),
                    image_user: Some("root".to_string()),
                },
                mounts: None,
                state: None,
            });
        }
        if id == "mcr.microsoft.com/devcontainers/rust:2-1-bookworm" {
            return Ok(DockerInspect {
                id: "sha256:39ad1c7264794d60e3bc449d9d8877a8e486d19ad8fba80f5369def6a2408392"
                    .to_string(),
                config: DockerInspectConfig {
                    labels: DockerConfigLabels {
                        metadata: Some(vec![
                            HashMap::from([(
                                "remoteUser".to_string(),
                                Value::String("vscode".to_string()),
                            )]),
                            HashMap::from([
                                (
                                    "capAdd".to_string(),
                                    Value::Array(vec![Value::String("SYS_PTRACE".to_string())]),
                                ),
                                (
                                    "securityOpt".to_string(),
                                    Value::Array(vec![Value::String(
                                        "seccomp=unconfined".to_string(),
                                    )]),
                                ),
                            ]),
                        ]),
                    },
                    image_user: Some("root".to_string()),
                    env: Vec::new(),
                },
                mounts: None,
                state: None,
            });
        }
        if id.starts_with("cli_") {
            return Ok(DockerInspect {
                id: "sha256:610e6cfca95280188b021774f8cf69dd6f49bdb6eebc34c5ee2010f4d51cc105"
                    .to_string(),
                config: DockerInspectConfig {
                    labels: DockerConfigLabels {
                        metadata: Some(vec![HashMap::from([(
                            "remoteUser".to_string(),
                            Value::String("node".to_string()),
                        )])]),
                    },
                    image_user: Some("root".to_string()),
                    env: vec!["PATH=/initial/path".to_string()],
                },
                mounts: None,
                state: None,
            });
        }
        if id == "found_docker_ps" {
            return Ok(DockerInspect {
                id: "sha256:610e6cfca95280188b021774f8cf69dd6f49bdb6eebc34c5ee2010f4d51cc105"
                    .to_string(),
                config: DockerInspectConfig {
                    labels: DockerConfigLabels {
                        metadata: Some(vec![HashMap::from([(
                            "remoteUser".to_string(),
                            Value::String("node".to_string()),
                        )])]),
                    },
                    image_user: Some("root".to_string()),
                    env: vec!["PATH=/initial/path".to_string()],
                },
                mounts: Some(vec![DockerInspectMount {
                    source: "/path/to/local/project".to_string(),
                    destination: "/workspaces/project".to_string(),
                }]),
                state: None,
            });
        }
        if id.starts_with("rust_a-") {
            return Ok(DockerInspect {
                id: "sha256:9da65c34ab809e763b13d238fd7a0f129fcabd533627d340f293308cb63620a0"
                    .to_string(),
                config: DockerInspectConfig {
                    labels: DockerConfigLabels {
                        metadata: Some(vec![
                            HashMap::from([(
                                "remoteUser".to_string(),
                                Value::String("vscode".to_string()),
                            )]),
                            HashMap::from([
                                (
                                    "capAdd".to_string(),
                                    Value::Array(vec![Value::String("SYS_PTRACE".to_string())]),
                                ),
                                (
                                    "securityOpt".to_string(),
                                    Value::Array(vec![Value::String(
                                        "seccomp=unconfined".to_string(),
                                    )]),
                                ),
                            ]),
                        ]),
                    },
                    image_user: Some("root".to_string()),
                    env: Vec::new(),
                },
                mounts: None,
                state: None,
            });
        }
        if id == "test_image:latest" {
            return Ok(DockerInspect {
                id: "sha256:610e6cfca95280188b021774f8cf69dd6f49bdb6eebc34c5ee2010f4d51cc104"
                    .to_string(),
                config: DockerInspectConfig {
                    labels: DockerConfigLabels {
                        metadata: Some(vec![HashMap::from([(
                            "remoteUser".to_string(),
                            Value::String("node".to_string()),
                        )])]),
                    },
                    env: Vec::new(),
                    image_user: Some("root".to_string()),
                },
                mounts: None,
                state: None,
            });
        }

        Err(DevContainerError::DockerNotAvailable)
    }
    async fn get_docker_compose_config(
        &self,
        config_files: &Vec<PathBuf>,
    ) -> Result<Option<DockerComposeConfig>, DevContainerError> {
        let project_path = PathBuf::from(TEST_PROJECT_PATH);
        if config_files.len() == 1
            && config_files.get(0)
                == Some(
                    &project_path
                        .join(".devcontainer")
                        .join("docker-compose.yml"),
                )
        {
            return Ok(Some(DockerComposeConfig {
                name: None,
                services: HashMap::from([
                    (
                        "devcontainer".to_string(),
                        DockerComposeService {
                            image: Some("test_image:latest".to_string()),
                            volumes: vec![MountDefinition {
                                source: Some("../..".to_string()),
                                target: "/workspaces".to_string(),
                                mount_type: Some("bind".to_string()),
                                ..Default::default()
                            }],
                            command: vec!["sleep".to_string(), "infinity".to_string()],
                            ..Default::default()
                        },
                    ),
                    (
                        "app".to_string(),
                        DockerComposeService {
                            build: Some(DockerComposeServiceBuild {
                                context: Some(".".to_string()),
                                dockerfile: Some("Dockerfile".to_string()),
                                args: None,
                                additional_contexts: None,
                                target: None,
                            }),
                            volumes: vec![MountDefinition {
                                source: Some("../..".to_string()),
                                target: "/workspaces".to_string(),
                                mount_type: Some("bind".to_string()),
                                ..Default::default()
                            }],
                            network_mode: Some("service:db".to_string()),
                            ..Default::default()
                        },
                    ),
                    (
                        "db".to_string(),
                        DockerComposeService {
                            image: Some("postgres:14.1".to_string()),
                            volumes: vec![MountDefinition {
                                source: Some("postgres-data".to_string()),
                                target: "/var/lib/postgresql/data".to_string(),
                                mount_type: Some("volume".to_string()),
                                ..Default::default()
                            }],
                            env_file: Some(vec![".env".to_string()]),
                            ..Default::default()
                        },
                    ),
                ]),
                volumes: HashMap::from([(
                    "postgres-data".to_string(),
                    DockerComposeVolume::default(),
                )]),
            }));
        }
        if config_files.len() == 1
            && config_files.get(0)
                == Some(
                    &project_path
                        .join(".devcontainer")
                        .join("docker-compose-context-parent.yml"),
                )
        {
            return Ok(Some(DockerComposeConfig {
                name: None,
                services: HashMap::from([(
                    "app".to_string(),
                    DockerComposeService {
                        build: Some(DockerComposeServiceBuild {
                            context: Some("..".to_string()),
                            dockerfile: Some(
                                PathBuf::from(".devcontainer")
                                    .join("Dockerfile")
                                    .display()
                                    .to_string(),
                            ),
                            args: None,
                            additional_contexts: None,
                            target: None,
                        }),
                        ..Default::default()
                    },
                )]),
                volumes: HashMap::new(),
            }));
        }
        if config_files.len() == 1
            && config_files.get(0)
                == Some(
                    &project_path
                        .join(".devcontainer")
                        .join("docker-compose-with-args.yml"),
                )
        {
            return Ok(Some(DockerComposeConfig {
                name: None,
                services: HashMap::from([(
                    "app".to_string(),
                    DockerComposeService {
                        build: Some(DockerComposeServiceBuild {
                            context: Some(".".to_string()),
                            dockerfile: Some("Dockerfile".to_string()),
                            args: Some(HashMap::from([(
                                "BASE_IMAGE".to_string(),
                                "test_image:latest".to_string(),
                            )])),
                            additional_contexts: None,
                            target: None,
                        }),
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            }));
        }
        if config_files.len() == 1
            && config_files.get(0)
                == Some(
                    &project_path
                        .join(".devcontainer")
                        .join("docker-compose-plain.yml"),
                )
        {
            return Ok(Some(DockerComposeConfig {
                name: None,
                services: HashMap::from([(
                    "app".to_string(),
                    DockerComposeService {
                        image: Some("test_image:latest".to_string()),
                        command: vec!["sleep".to_string(), "infinity".to_string()],
                        ..Default::default()
                    },
                )]),
                ..Default::default()
            }));
        }
        Err(DevContainerError::DockerNotAvailable)
    }
    async fn docker_compose_build(
        &self,
        _config_files: &Vec<PathBuf>,
        _project_name: &str,
        _services: Option<&Vec<String>>,
    ) -> Result<(), DevContainerError> {
        self.compose_build_services
            .lock()
            .expect("should be available")
            .push(_services.cloned());
        Ok(())
    }
    async fn run_docker_exec(
        &self,
        container_id: &str,
        remote_folder: &str,
        user: &str,
        env: &HashMap<String, String>,
        inner_command: Command,
    ) -> Result<(), DevContainerError> {
        let mut record = self
            .exec_commands_recorded
            .lock()
            .expect("should be available");
        record.push(RecordedExecCommand {
            _container_id: container_id.to_string(),
            _remote_folder: remote_folder.to_string(),
            _user: user.to_string(),
            env: env.clone(),
            _inner_command: inner_command,
        });
        Ok(())
    }
    async fn start_container(&self, _id: &str) -> Result<(), DevContainerError> {
        Err(DevContainerError::DockerNotAvailable)
    }
    async fn find_process_by_filters(
        &self,
        _filters: Vec<String>,
    ) -> Result<Option<DockerPs>, DevContainerError> {
        if let Some(ids) = self
            .duplicate_container_ids
            .lock()
            .expect("should be available")
            .clone()
        {
            return Err(DevContainerError::MultipleMatchingContainers(ids));
        }
        Ok(Some(DockerPs {
            id: "found_docker_ps".to_string(),
        }))
    }
    fn supports_compose_buildkit(&self) -> bool {
        !self.podman && self.has_buildx
    }
    fn docker_cli(&self) -> String {
        if self.podman {
            "podman".to_string()
        } else {
            "docker".to_string()
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct TestCommand {
    pub(crate) program: String,
    pub(crate) args: Vec<String>,
}

pub(crate) struct TestCommandRunner {
    commands_recorded: Mutex<Vec<TestCommand>>,
}

impl TestCommandRunner {
    fn new() -> Self {
        Self {
            commands_recorded: Mutex::new(Vec::new()),
        }
    }

    fn commands_by_program(&self, program: &str) -> Vec<TestCommand> {
        let record = self.commands_recorded.lock().expect("poisoned");
        record
            .iter()
            .filter(|r| r.program == program)
            .map(|r| r.clone())
            .collect()
    }
}

#[async_trait]
impl CommandRunner for TestCommandRunner {
    async fn run_command(&self, command: &mut Command) -> Result<Output, std::io::Error> {
        let mut record = self.commands_recorded.lock().expect("poisoned");

        record.push(TestCommand {
            program: command.get_program().display().to_string(),
            args: command
                .get_args()
                .map(|a| a.display().to_string())
                .collect(),
        });

        Ok(Output {
            status: ExitStatus::default(),
            stdout: vec![],
            stderr: vec![],
        })
    }
}

fn fake_http_client() -> Arc<dyn HttpClient> {
    FakeHttpClient::create(|request| async move {
        let (parts, _body) = request.into_parts();
        if parts.uri.path() == "/token" {
            let token_response = TokenResponse {
                token: "token".to_string(),
            };
            return Ok(http::Response::builder()
                .status(200)
                .body(http_client::AsyncBody::from(
                    serde_json_lenient::to_string(&token_response).unwrap(),
                ))
                .unwrap());
        }

        // OCI specific things
        if parts.uri.path() == "/v2/devcontainers/features/docker-in-docker/manifests/2" {
            let response = r#"
                    {
                        "schemaVersion": 2,
                        "mediaType": "application/vnd.oci.image.manifest.v1+json",
                        "config": {
                            "mediaType": "application/vnd.devcontainers",
                            "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
                            "size": 2
                        },
                        "layers": [
                            {
                                "mediaType": "application/vnd.devcontainers.layer.v1+tar",
                                "digest": "sha256:bc7ab0d8d8339416e1491419ab9ffe931458d0130110f4b18351b0fa184e67d5",
                                "size": 59392,
                                "annotations": {
                                    "org.opencontainers.image.title": "devcontainer-feature-docker-in-docker.tgz"
                                }
                            }
                        ],
                        "annotations": {
                            "dev.containers.metadata": "{\"id\":\"docker-in-docker\",\"version\":\"2.16.1\",\"name\":\"Docker (Docker-in-Docker)\",\"documentationURL\":\"https://github.com/devcontainers/features/tree/main/src/docker-in-docker\",\"description\":\"Create child containers *inside* a container, independent from the host's docker instance. Installs Docker extension in the container along with needed CLIs.\",\"options\":{\"version\":{\"type\":\"string\",\"proposals\":[\"latest\",\"none\",\"20.10\"],\"default\":\"latest\",\"description\":\"Select or enter a Docker/Moby Engine version. (Availability can vary by OS version.)\"},\"moby\":{\"type\":\"boolean\",\"default\":true,\"description\":\"Install OSS Moby build instead of Docker CE\"},\"mobyBuildxVersion\":{\"type\":\"string\",\"default\":\"latest\",\"description\":\"Install a specific version of moby-buildx when using Moby\"},\"dockerDashComposeVersion\":{\"type\":\"string\",\"enum\":[\"none\",\"v1\",\"v2\"],\"default\":\"v2\",\"description\":\"Default version of Docker Compose (v1, v2 or none)\"},\"azureDnsAutoDetection\":{\"type\":\"boolean\",\"default\":true,\"description\":\"Allow automatically setting the dockerd DNS server when the installation script detects it is running in Azure\"},\"dockerDefaultAddressPool\":{\"type\":\"string\",\"default\":\"\",\"proposals\":[],\"description\":\"Define default address pools for Docker networks. e.g. base=192.168.0.0/16,size=24\"},\"installDockerBuildx\":{\"type\":\"boolean\",\"default\":true,\"description\":\"Install Docker Buildx\"},\"installDockerComposeSwitch\":{\"type\":\"boolean\",\"default\":false,\"description\":\"Install Compose Switch (provided docker compose is available) which is a replacement to the Compose V1 docker-compose (python) executable. It translates the command line into Compose V2 docker compose then runs the latter.\"},\"disableIp6tables\":{\"type\":\"boolean\",\"default\":false,\"description\":\"Disable ip6tables (this option is only applicable for Docker versions 27 and greater)\"}},\"entrypoint\":\"/usr/local/share/docker-init.sh\",\"privileged\":true,\"containerEnv\":{\"DOCKER_BUILDKIT\":\"1\"},\"customizations\":{\"vscode\":{\"extensions\":[\"ms-azuretools.vscode-containers\"],\"settings\":{\"github.copilot.chat.codeGeneration.instructions\":[{\"text\":\"This dev container includes the Docker CLI (`docker`) pre-installed and available on the `PATH` for running and managing containers using a dedicated Docker daemon running inside the dev container.\"}]}}},\"mounts\":[{\"source\":\"dind-var-lib-docker-${devcontainerId}\",\"target\":\"/var/lib/docker\",\"type\":\"volume\"}],\"installsAfter\":[\"ghcr.io/devcontainers/features/common-utils\"]}",
                            "com.github.package.type": "devcontainer_feature"
                        }
                    }
                    "#;
            return Ok(http::Response::builder()
                .status(200)
                .body(http_client::AsyncBody::from(response))
                .unwrap());
        }

        if parts.uri.path()
            == "/v2/devcontainers/features/docker-in-docker/blobs/sha256:bc7ab0d8d8339416e1491419ab9ffe931458d0130110f4b18351b0fa184e67d5"
        {
            let response = build_tarball(vec![
                ("./NOTES.md", r#"
                        ## Limitations

                        This docker-in-docker Dev Container Feature is roughly based on the [official docker-in-docker wrapper script](https://github.com/moby/moby/blob/master/hack/dind) that is part of the [Moby project](https://mobyproject.org/). With this in mind:
                        * As the name implies, the Feature is expected to work when the host is running Docker (or the OSS Moby container engine it is built on). It may be possible to get running in other container engines, but it has not been tested with them.
                        * The host and the container must be running on the same chip architecture. You will not be able to use it with an emulated x86 image with Docker Desktop on an Apple Silicon Mac, like in this example:
                          ```
                          FROM --platform=linux/amd64 mcr.microsoft.com/devcontainers/typescript-node:16
                          ```
                          See [Issue #219](https://github.com/devcontainers/features/issues/219) for more details.


                        ## OS Support

                        This Feature should work on recent versions of Debian/Ubuntu-based distributions with the `apt` package manager installed.

                        Debian Trixie (13) does not include moby-cli and related system packages, so the feature cannot install with "moby": "true". To use this feature on Trixie, please set "moby": "false" or choose a different base image (for example, Ubuntu 24.04).

                        `bash` is required to execute the `install.sh` script."#),
                ("./README.md", r#"
                        # Docker (Docker-in-Docker) (docker-in-docker)

                        Create child containers *inside* a container, independent from the host's docker instance. Installs Docker extension in the container along with needed CLIs.

                        ## Example Usage

                        ```json
                        "features": {
                            "ghcr.io/devcontainers/features/docker-in-docker:2": {}
                        }
                        ```

                        ## Options

                        | Options Id | Description | Type | Default Value |
                        |-----|-----|-----|-----|
                        | version | Select or enter a Docker/Moby Engine version. (Availability can vary by OS version.) | string | latest |
                        | moby | Install OSS Moby build instead of Docker CE | boolean | true |
                        | mobyBuildxVersion | Install a specific version of moby-buildx when using Moby | string | latest |
                        | dockerDashComposeVersion | Default version of Docker Compose (v1, v2 or none) | string | v2 |
                        | azureDnsAutoDetection | Allow automatically setting the dockerd DNS server when the installation script detects it is running in Azure | boolean | true |
                        | dockerDefaultAddressPool | Define default address pools for Docker networks. e.g. base=192.168.0.0/16,size=24 | string | - |
                        | installDockerBuildx | Install Docker Buildx | boolean | true |
                        | installDockerComposeSwitch | Install Compose Switch (provided docker compose is available) which is a replacement to the Compose V1 docker-compose (python) executable. It translates the command line into Compose V2 docker compose then runs the latter. | boolean | false |
                        | disableIp6tables | Disable ip6tables (this option is only applicable for Docker versions 27 and greater) | boolean | false |

                        ## Customizations

                        ### VS Code Extensions

                        - `ms-azuretools.vscode-containers`

                        ## Limitations

                        This docker-in-docker Dev Container Feature is roughly based on the [official docker-in-docker wrapper script](https://github.com/moby/moby/blob/master/hack/dind) that is part of the [Moby project](https://mobyproject.org/). With this in mind:
                        * As the name implies, the Feature is expected to work when the host is running Docker (or the OSS Moby container engine it is built on). It may be possible to get running in other container engines, but it has not been tested with them.
                        * The host and the container must be running on the same chip architecture. You will not be able to use it with an emulated x86 image with Docker Desktop on an Apple Silicon Mac, like in this example:
                          ```
                          FROM --platform=linux/amd64 mcr.microsoft.com/devcontainers/typescript-node:16
                          ```
                          See [Issue #219](https://github.com/devcontainers/features/issues/219) for more details.


                        ## OS Support

                        This Feature should work on recent versions of Debian/Ubuntu-based distributions with the `apt` package manager installed.

                        `bash` is required to execute the `install.sh` script.


                        ---

                        _Note: This file was auto-generated from the [devcontainer-feature.json](https://github.com/devcontainers/features/blob/main/src/docker-in-docker/devcontainer-feature.json).  Add additional notes to a `NOTES.md`._"#),
                ("./devcontainer-feature.json", r#"
                        {
                          "id": "docker-in-docker",
                          "version": "2.16.1",
                          "name": "Docker (Docker-in-Docker)",
                          "documentationURL": "https://github.com/devcontainers/features/tree/main/src/docker-in-docker",
                          "description": "Create child containers *inside* a container, independent from the host's docker instance. Installs Docker extension in the container along with needed CLIs.",
                          "options": {
                            "version": {
                              "type": "string",
                              "proposals": [
                                "latest",
                                "none",
                                "20.10"
                              ],
                              "default": "latest",
                              "description": "Select or enter a Docker/Moby Engine version. (Availability can vary by OS version.)"
                            },
                            "moby": {
                              "type": "boolean",
                              "default": true,
                              "description": "Install OSS Moby build instead of Docker CE"
                            },
                            "mobyBuildxVersion": {
                              "type": "string",
                              "default": "latest",
                              "description": "Install a specific version of moby-buildx when using Moby"
                            },
                            "dockerDashComposeVersion": {
                              "type": "string",
                              "enum": [
                                "none",
                                "v1",
                                "v2"
                              ],
                              "default": "v2",
                              "description": "Default version of Docker Compose (v1, v2 or none)"
                            },
                            "azureDnsAutoDetection": {
                              "type": "boolean",
                              "default": true,
                              "description": "Allow automatically setting the dockerd DNS server when the installation script detects it is running in Azure"
                            },
                            "dockerDefaultAddressPool": {
                              "type": "string",
                              "default": "",
                              "proposals": [],
                              "description": "Define default address pools for Docker networks. e.g. base=192.168.0.0/16,size=24"
                            },
                            "installDockerBuildx": {
                              "type": "boolean",
                              "default": true,
                              "description": "Install Docker Buildx"
                            },
                            "installDockerComposeSwitch": {
                              "type": "boolean",
                              "default": false,
                              "description": "Install Compose Switch (provided docker compose is available) which is a replacement to the Compose V1 docker-compose (python) executable. It translates the command line into Compose V2 docker compose then runs the latter."
                            },
                            "disableIp6tables": {
                              "type": "boolean",
                              "default": false,
                              "description": "Disable ip6tables (this option is only applicable for Docker versions 27 and greater)"
                            }
                          },
                          "entrypoint": "/usr/local/share/docker-init.sh",
                          "privileged": true,
                          "containerEnv": {
                            "DOCKER_BUILDKIT": "1"
                          },
                          "customizations": {
                            "vscode": {
                              "extensions": [
                                "ms-azuretools.vscode-containers"
                              ],
                              "settings": {
                                "github.copilot.chat.codeGeneration.instructions": [
                                  {
                                    "text": "This dev container includes the Docker CLI (`docker`) pre-installed and available on the `PATH` for running and managing containers using a dedicated Docker daemon running inside the dev container."
                                  }
                                ]
                              }
                            }
                          },
                          "mounts": [
                            {
                              "source": "dind-var-lib-docker-${devcontainerId}",
                              "target": "/var/lib/docker",
                              "type": "volume"
                            }
                          ],
                          "installsAfter": [
                            "ghcr.io/devcontainers/features/common-utils"
                          ]
                        }"#),
                ("./install.sh", r#"
                    #!/usr/bin/env bash
                    #-------------------------------------------------------------------------------------------------------------
                    # Copyright (c) Microsoft Corporation. All rights reserved.
                    # Licensed under the MIT License. See https://go.microsoft.com/fwlink/?linkid=2090316 for license information.
                    #-------------------------------------------------------------------------------------------------------------
                    #
                    # Docs: https://github.com/microsoft/vscode-dev-containers/blob/main/script-library/docs/docker-in-docker.md
                    # Maintainer: The Dev Container spec maintainers


                    DOCKER_VERSION="${VERSION:-"latest"}" # The Docker/Moby Engine + CLI should match in version
                    USE_MOBY="${MOBY:-"true"}"
                    MOBY_BUILDX_VERSION="${MOBYBUILDXVERSION:-"latest"}"
                    DOCKER_DASH_COMPOSE_VERSION="${DOCKERDASHCOMPOSEVERSION:-"v2"}" #v1, v2 or none
                    AZURE_DNS_AUTO_DETECTION="${AZUREDNSAUTODETECTION:-"true"}"
                    DOCKER_DEFAULT_ADDRESS_POOL="${DOCKERDEFAULTADDRESSPOOL:-""}"
                    USERNAME="${USERNAME:-"${_REMOTE_USER:-"automatic"}"}"
                    INSTALL_DOCKER_BUILDX="${INSTALLDOCKERBUILDX:-"true"}"
                    INSTALL_DOCKER_COMPOSE_SWITCH="${INSTALLDOCKERCOMPOSESWITCH:-"false"}"
                    MICROSOFT_GPG_KEYS_URI="https://packages.microsoft.com/keys/microsoft.asc"
                    MICROSOFT_GPG_KEYS_ROLLING_URI="https://packages.microsoft.com/keys/microsoft-rolling.asc"
                    DOCKER_MOBY_ARCHIVE_VERSION_CODENAMES="trixie bookworm buster bullseye bionic focal jammy noble"
                    DOCKER_LICENSED_ARCHIVE_VERSION_CODENAMES="trixie bookworm buster bullseye bionic focal hirsute impish jammy noble"
                    DISABLE_IP6_TABLES="${DISABLEIP6TABLES:-false}"

                    # Default: Exit on any failure.
                    set -e

                    # Clean up
                    rm -rf /var/lib/apt/lists/*

                    # Setup STDERR.
                    err() {
                        echo "(!) $*" >&2
                    }

                    if [ "$(id -u)" -ne 0 ]; then
                        err 'Script must be run as root. Use sudo, su, or add "USER root" to your Dockerfile before running this script.'
                        exit 1
                    fi

                    ###################
                    # Helper Functions
                    # See: https://github.com/microsoft/vscode-dev-containers/blob/main/script-library/shared/utils.sh
                    ###################

                    # Determine the appropriate non-root user
                    if [ "${USERNAME}" = "auto" ] || [ "${USERNAME}" = "automatic" ]; then
                        USERNAME=""
                        POSSIBLE_USERS=("vscode" "node" "codespace" "$(awk -v val=1000 -F ":" '$3==val{print $1}' /etc/passwd)")
                        for CURRENT_USER in "${POSSIBLE_USERS[@]}"; do
                            if id -u ${CURRENT_USER} > /dev/null 2>&1; then
                                USERNAME=${CURRENT_USER}
                                break
                            fi
                        done
                        if [ "${USERNAME}" = "" ]; then
                            USERNAME=root
                        fi
                    elif [ "${USERNAME}" = "none" ] || ! id -u ${USERNAME} > /dev/null 2>&1; then
                        USERNAME=root
                    fi

                    # Package manager update function
                    pkg_mgr_update() {
                        case ${ADJUSTED_ID} in
                            debian)
                                if [ "$(find /var/lib/apt/lists/* | wc -l)" = "0" ]; then
                                    echo "Running apt-get update..."
                                    apt-get update -y
                                fi
                                ;;
                            rhel)
                                if [ ${PKG_MGR_CMD} = "microdnf" ]; then
                                    cache_check_dir="/var/cache/yum"
                                else
                                    cache_check_dir="/var/cache/${PKG_MGR_CMD}"
                                fi
                                if [ "$(ls ${cache_check_dir}/* 2>/dev/null | wc -l)" = 0 ]; then
                                    echo "Running ${PKG_MGR_CMD} makecache ..."
                                    ${PKG_MGR_CMD} makecache
                                fi
                                ;;
                        esac
                    }

                    # Checks if packages are installed and installs them if not
                    check_packages() {
                        case ${ADJUSTED_ID} in
                            debian)
                                if ! dpkg -s "$@" > /dev/null 2>&1; then
                                    pkg_mgr_update
                                    apt-get -y install --no-install-recommends "$@"
                                fi
                                ;;
                            rhel)
                                if ! rpm -q "$@" > /dev/null 2>&1; then
                                    pkg_mgr_update
                                    ${PKG_MGR_CMD} -y install "$@"
                                fi
                                ;;
                        esac
                    }

                    # Figure out correct version of a three part version number is not passed
                    find_version_from_git_tags() {
                        local variable_name=$1
                        local requested_version=${!variable_name}
                        if [ "${requested_version}" = "none" ]; then return; fi
                        local repository=$2
                        local prefix=${3:-"tags/v"}
                        local separator=${4:-"."}
                        local last_part_optional=${5:-"false"}
                        if [ "$(echo "${requested_version}" | grep -o "." | wc -l)" != "2" ]; then
                            local escaped_separator=${separator//./\\.}
                            local last_part
                            if [ "${last_part_optional}" = "true" ]; then
                                last_part="(${escaped_separator}[0-9]+)?"
                            else
                                last_part="${escaped_separator}[0-9]+"
                            fi
                            local regex="${prefix}\\K[0-9]+${escaped_separator}[0-9]+${last_part}$"
                            local version_list="$(git ls-remote --tags ${repository} | grep -oP "${regex}" | tr -d ' ' | tr "${separator}" "." | sort -rV)"
                            if [ "${requested_version}" = "latest" ] || [ "${requested_version}" = "current" ] || [ "${requested_version}" = "lts" ]; then
                                declare -g ${variable_name}="$(echo "${version_list}" | head -n 1)"
                            else
                                set +e
                                    declare -g ${variable_name}="$(echo "${version_list}" | grep -E -m 1 "^${requested_version//./\\.}([\\.\\s]|$)")"
                                set -e
                            fi
                        fi
                        if [ -z "${!variable_name}" ] || ! echo "${version_list}" | grep "^${!variable_name//./\\.}$" > /dev/null 2>&1; then
                            err "Invalid ${variable_name} value: ${requested_version}\nValid values:\n${version_list}" >&2
                            exit 1
                        fi
                        echo "${variable_name}=${!variable_name}"
                    }

                    # Use semver logic to decrement a version number then look for the closest match
                    find_prev_version_from_git_tags() {
                        local variable_name=$1
                        local current_version=${!variable_name}
                        local repository=$2
                        # Normally a "v" is used before the version number, but support alternate cases
                        local prefix=${3:-"tags/v"}
                        # Some repositories use "_" instead of "." for version number part separation, support that
                        local separator=${4:-"."}
                        # Some tools release versions that omit the last digit (e.g. go)
                        local last_part_optional=${5:-"false"}
                        # Some repositories may have tags that include a suffix (e.g. actions/node-versions)
                        local version_suffix_regex=$6
                        # Try one break fix version number less if we get a failure. Use "set +e" since "set -e" can cause failures in valid scenarios.
                        set +e
                            major="$(echo "${current_version}" | grep -oE '^[0-9]+' || echo '')"
                            minor="$(echo "${current_version}" | grep -oP '^[0-9]+\.\K[0-9]+' || echo '')"
                            breakfix="$(echo "${current_version}" | grep -oP '^[0-9]+\.[0-9]+\.\K[0-9]+' 2>/dev/null || echo '')"

                            if [ "${minor}" = "0" ] && [ "${breakfix}" = "0" ]; then
                                ((major=major-1))
                                declare -g ${variable_name}="${major}"
                                # Look for latest version from previous major release
                                find_version_from_git_tags "${variable_name}" "${repository}" "${prefix}" "${separator}" "${last_part_optional}"
                            # Handle situations like Go's odd version pattern where "0" releases omit the last part
                            elif [ "${breakfix}" = "" ] || [ "${breakfix}" = "0" ]; then
                                ((minor=minor-1))
                                declare -g ${variable_name}="${major}.${minor}"
                                # Look for latest version from previous minor release
                                find_version_from_git_tags "${variable_name}" "${repository}" "${prefix}" "${separator}" "${last_part_optional}"
                            else
                                ((breakfix=breakfix-1))
                                if [ "${breakfix}" = "0" ] && [ "${last_part_optional}" = "true" ]; then
                                    declare -g ${variable_name}="${major}.${minor}"
                                else
                                    declare -g ${variable_name}="${major}.${minor}.${breakfix}"
                                fi
                            fi
                        set -e
                    }

                    # Function to fetch the version released prior to the latest version
                    get_previous_version() {
                        local url=$1
                        local repo_url=$2
                        local variable_name=$3
                        prev_version=${!variable_name}

                        output=$(curl -s "$repo_url");
                        if echo "$output" | jq -e 'type == "object"' > /dev/null; then
                          message=$(echo "$output" | jq -r '.message')

                          if [[ $message == "API rate limit exceeded"* ]]; then
                                echo -e "\nAn attempt to find latest version using GitHub Api Failed... \nReason: ${message}"
                                echo -e "\nAttempting to find latest version using GitHub tags."
                                find_prev_version_from_git_tags prev_version "$url" "tags/v"
                                declare -g ${variable_name}="${prev_version}"
                           fi
                        elif echo "$output" | jq -e 'type == "array"' > /dev/null; then
                            echo -e "\nAttempting to find latest version using GitHub Api."
                            version=$(echo "$output" | jq -r '.[1].tag_name')
                            declare -g ${variable_name}="${version#v}"
                        fi
                        echo "${variable_name}=${!variable_name}"
                    }

                    get_github_api_repo_url() {
                        local url=$1
                        echo "${url/https:\/\/github.com/https:\/\/api.github.com\/repos}/releases"
                    }

                    ###########################################
                    # Start docker-in-docker installation
                    ###########################################

                    # Ensure apt is in non-interactive to avoid prompts
                    export DEBIAN_FRONTEND=noninteractive

                    # Source /etc/os-release to get OS info
                    . /etc/os-release

                    # Determine adjusted ID and package manager
                    if [ "${ID}" = "debian" ] || [ "${ID_LIKE}" = "debian" ]; then
                        ADJUSTED_ID="debian"
                        PKG_MGR_CMD="apt-get"
                        # Use dpkg for Debian-based systems
                        architecture="$(dpkg --print-architecture 2>/dev/null || uname -m)"
                    elif [[ "${ID}" = "rhel" || "${ID}" = "fedora" || "${ID}" = "azurelinux" || "${ID}" = "mariner" || "${ID_LIKE}" = *"rhel"* || "${ID_LIKE}" = *"fedora"* || "${ID_LIKE}" = *"azurelinux"* || "${ID_LIKE}" = *"mariner"* ]]; then
                        ADJUSTED_ID="rhel"
                        # Determine the appropriate package manager for RHEL-based systems
                        for pkg_mgr in tdnf dnf microdnf yum; do
                            if command -v "$pkg_mgr" >/dev/null 2>&1; then
                                PKG_MGR_CMD="$pkg_mgr"
                                break
                            fi
                        done

                        if [ -z "${PKG_MGR_CMD}" ]; then
                            err "Unable to find a supported package manager (tdnf, dnf, microdnf, yum)"
                            exit 1
                        fi

                        architecture="$(rpm --eval '%{_arch}' 2>/dev/null || uname -m)"
                    else
                        err "Linux distro ${ID} not supported."
                        exit 1
                    fi

                    # Azure Linux specific setup
                    if [ "${ID}" = "azurelinux" ]; then
                        VERSION_CODENAME="azurelinux${VERSION_ID}"
                    fi

                    # Prevent attempting to install Moby on Debian trixie (packages removed)
                    if [ "${USE_MOBY}" = "true" ] && [ "${ID}" = "debian" ] && [ "${VERSION_CODENAME}" = "trixie" ]; then
                        err "The 'moby' option is not supported on Debian 'trixie' because 'moby-cli' and related system packages have been removed from that distribution."
                        err "To continue, either set the feature option '\"moby\": false' or use a different base image (for example: 'debian:bookworm' or 'ubuntu-24.04')."
                        exit 1
                    fi

                    # Check if distro is supported
                    if [ "${USE_MOBY}" = "true" ]; then
                        if [ "${ADJUSTED_ID}" = "debian" ]; then
                            if [[ "${DOCKER_MOBY_ARCHIVE_VERSION_CODENAMES}" != *"${VERSION_CODENAME}"* ]]; then
                                err "Unsupported distribution version '${VERSION_CODENAME}'. To resolve, either: (1) set feature option '\"moby\": false' , or (2) choose a compatible OS distribution"
                                err "Supported distributions include: ${DOCKER_MOBY_ARCHIVE_VERSION_CODENAMES}"
                                exit 1
                            fi
                            echo "(*) ${VERSION_CODENAME} is supported for Moby installation  - setting up Microsoft repository"
                        elif [ "${ADJUSTED_ID}" = "rhel" ]; then
                            if [ "${ID}" = "azurelinux" ] || [ "${ID}" = "mariner" ]; then
                                echo " (*) ${ID} ${VERSION_ID} detected - using Microsoft repositories for Moby packages"
                            else
                                echo "RHEL-based system (${ID}) detected - Moby packages may require additional configuration"
                            fi
                        fi
                    else
                        if [ "${ADJUSTED_ID}" = "debian" ]; then
                            if [[ "${DOCKER_LICENSED_ARCHIVE_VERSION_CODENAMES}" != *"${VERSION_CODENAME}"* ]]; then
                                err "Unsupported distribution version '${VERSION_CODENAME}'. To resolve, please choose a compatible OS distribution"
                                err "Supported distributions include: ${DOCKER_LICENSED_ARCHIVE_VERSION_CODENAMES}"
                                exit 1
                            fi
                            echo "(*) ${VERSION_CODENAME} is supported for Docker CE installation (supported: ${DOCKER_LICENSED_ARCHIVE_VERSION_CODENAMES}) - setting up Docker repository"
                        elif [ "${ADJUSTED_ID}" = "rhel" ]; then

                            echo "RHEL-based system (${ID}) detected - using Docker CE packages"
                        fi
                    fi

                    # Install base dependencies
                    base_packages="curl ca-certificates pigz iptables gnupg2 wget jq"
                    case ${ADJUSTED_ID} in
                        debian)
                            check_packages apt-transport-https $base_packages dirmngr
                            ;;
                        rhel)
                            check_packages $base_packages tar gawk shadow-utils policycoreutils  procps-ng systemd-libs systemd-devel

                            ;;
                    esac

                    # Install git if not already present
                    if ! command -v git >/dev/null 2>&1; then
                        check_packages git
                    fi

                    # Update CA certificates to ensure HTTPS connections work properly
                    # This is especially important for Ubuntu 24.04 (Noble) and Debian Trixie
                    # Only run for Debian-based systems (RHEL uses update-ca-trust instead)
                    if [ "${ADJUSTED_ID}" = "debian" ] && command -v update-ca-certificates > /dev/null 2>&1; then
                        update-ca-certificates
                    fi

                    # Swap to legacy iptables for compatibility (Debian only)
                    if [ "${ADJUSTED_ID}" = "debian" ] && type iptables-legacy > /dev/null 2>&1; then
                        update-alternatives --set iptables /usr/sbin/iptables-legacy
                        update-alternatives --set ip6tables /usr/sbin/ip6tables-legacy
                    fi

                    # Set up the necessary repositories
                    if [ "${USE_MOBY}" = "true" ]; then
                        # Name of open source engine/cli
                        engine_package_name="moby-engine"
                        cli_package_name="moby-cli"

                        case ${ADJUSTED_ID} in
                            debian)
                                # Import key safely and import Microsoft apt repo
                                {
                                    curl -sSL ${MICROSOFT_GPG_KEYS_URI}
                                    curl -sSL ${MICROSOFT_GPG_KEYS_ROLLING_URI}
                                } | gpg --dearmor > /usr/share/keyrings/microsoft-archive-keyring.gpg
                                echo "deb [arch=${architecture} signed-by=/usr/share/keyrings/microsoft-archive-keyring.gpg] https://packages.microsoft.com/repos/microsoft-${ID}-${VERSION_CODENAME}-prod ${VERSION_CODENAME} main" > /etc/apt/sources.list.d/microsoft.list
                                ;;
                            rhel)
                                echo "(*) ${ID} detected - checking for Moby packages..."

                                # Check if moby packages are available in default repos
                                if ${PKG_MGR_CMD} list available moby-engine >/dev/null 2>&1; then
                                    echo "(*) Using built-in ${ID} Moby packages"
                                else
                                    case "${ID}" in
                                        azurelinux)
                                            echo "(*) Moby packages not found in Azure Linux repositories"
                                            echo "(*) For Azure Linux, Docker CE ('moby': false) is recommended"
                                            err "Moby packages are not available for Azure Linux ${VERSION_ID}."
                                            err "Recommendation: Use '\"moby\": false' to install Docker CE instead."
                                            exit 1
                                            ;;
                                        mariner)
                                            echo "(*) Adding Microsoft repository for CBL-Mariner..."
                                            # Add Microsoft repository if packages aren't available locally
                                            curl -sSL ${MICROSOFT_GPG_KEYS_URI} | gpg --dearmor > /etc/pki/rpm-gpg/microsoft.gpg
                                            cat > /etc/yum.repos.d/microsoft.repo << EOF
                    [microsoft]
                    name=Microsoft Repository
                    baseurl=https://packages.microsoft.com/repos/microsoft-cbl-mariner-2.0-prod-base/
                    enabled=1
                    gpgcheck=1
                    gpgkey=file:///etc/pki/rpm-gpg/microsoft.gpg
                    EOF
                                    # Verify packages are available after adding repo
                                    pkg_mgr_update
                                    if ! ${PKG_MGR_CMD} list available moby-engine >/dev/null 2>&1; then
                                        echo "(*) Moby packages not found in Microsoft repository either"
                                        err "Moby packages are not available for CBL-Mariner ${VERSION_ID}."
                                        err "Recommendation: Use '\"moby\": false' to install Docker CE instead."
                                        exit 1
                                    fi
                                    ;;
                                *)
                                    err "Moby packages are not available for ${ID}. Please use 'moby': false option."
                                    exit 1
                                    ;;
                                esac
                            fi
                            ;;
                        esac
                    else
                        # Name of licensed engine/cli
                        engine_package_name="docker-ce"
                        cli_package_name="docker-ce-cli"
                        case ${ADJUSTED_ID} in
                            debian)
                                curl -fsSL https://download.docker.com/linux/${ID}/gpg | gpg --dearmor > /usr/share/keyrings/docker-archive-keyring.gpg
                                echo "deb [arch=$(dpkg --print-architecture) signed-by=/usr/share/keyrings/docker-archive-keyring.gpg] https://download.docker.com/linux/${ID} ${VERSION_CODENAME} stable" > /etc/apt/sources.list.d/docker.list
                                ;;
                            rhel)
                                # Docker CE repository setup for RHEL-based systems
                                setup_docker_ce_repo() {
                                    curl -fsSL https://download.docker.com/linux/centos/gpg > /etc/pki/rpm-gpg/docker-ce.gpg
                                    cat > /etc/yum.repos.d/docker-ce.repo << EOF
                    [docker-ce-stable]
                    name=Docker CE Stable
                    baseurl=https://download.docker.com/linux/centos/9/\$basearch/stable
                    enabled=1
                    gpgcheck=1
                    gpgkey=file:///etc/pki/rpm-gpg/docker-ce.gpg
                    skip_if_unavailable=1
                    module_hotfixes=1
                    EOF
                                }
                                install_azure_linux_deps() {
                                    echo "(*) Installing device-mapper libraries for Docker CE..."
                                    [ "${ID}" != "mariner" ] && ${PKG_MGR_CMD} -y install device-mapper-libs 2>/dev/null || echo "(*) Device-mapper install failed, proceeding"
                                    echo "(*) Installing additional Docker CE dependencies..."
                                    ${PKG_MGR_CMD} -y install libseccomp libtool-ltdl systemd-libs libcgroup tar xz || {
                                        echo "(*) Some optional dependencies could not be installed, continuing..."
                                    }
                                }
                                setup_selinux_context() {
                                    if command -v getenforce >/dev/null 2>&1 && [ "$(getenforce 2>/dev/null)" != "Disabled" ]; then
                                        echo "(*) Creating minimal SELinux context for Docker compatibility..."
                                        mkdir -p /etc/selinux/targeted/contexts/files/ 2>/dev/null || true
                                        echo "/var/lib/docker(/.*)? system_u:object_r:container_file_t:s0" >> /etc/selinux/targeted/contexts/files/file_contexts.local 2>/dev/null || true
                                    fi
                                }

                                # Special handling for RHEL Docker CE installation
                                case "${ID}" in
                                    azurelinux|mariner)
                                        echo "(*) ${ID} detected"
                                        echo "(*) Note: Moby packages work better on Azure Linux. Consider using 'moby': true"
                                        echo "(*) Setting up Docker CE repository..."

                                        setup_docker_ce_repo
                                        install_azure_linux_deps

                                        if [ "${USE_MOBY}" != "true" ]; then
                                            echo "(*) Docker CE installation for Azure Linux - skipping container-selinux"
                                            echo "(*) Note: SELinux policies will be minimal but Docker will function normally"
                                            setup_selinux_context
                                        else
                                            echo "(*) Using Moby - container-selinux not required"
                                        fi
                                        ;;
                                    *)
                                        # Standard RHEL/CentOS/Fedora approach
                                        if command -v dnf >/dev/null 2>&1; then
                                            dnf config-manager --add-repo https://download.docker.com/linux/centos/docker-ce.repo
                                        elif command -v yum-config-manager >/dev/null 2>&1; then
                                            yum-config-manager --add-repo https://download.docker.com/linux/centos/docker-ce.repo
                                        else
                                            # Manual fallback
                                            setup_docker_ce_repo
                                fi
                                ;;
                            esac
                            ;;
                        esac
                    fi

                    # Refresh package database
                    case ${ADJUSTED_ID} in
                        debian)
                            apt-get update
                            ;;
                        rhel)
                            pkg_mgr_update
                            ;;
                    esac

                    # Soft version matching
                    if [ "${DOCKER_VERSION}" = "latest" ] || [ "${DOCKER_VERSION}" = "lts" ] || [ "${DOCKER_VERSION}" = "stable" ]; then
                        # Empty, meaning grab whatever "latest" is in apt repo
                        engine_version_suffix=""
                        cli_version_suffix=""
                    else
                        case ${ADJUSTED_ID} in
                            debian)
                        # Fetch a valid version from the apt-cache (eg: the Microsoft repo appends +azure, breakfix, etc...)
                        docker_version_dot_escaped="${DOCKER_VERSION//./\\.}"
                        docker_version_dot_plus_escaped="${docker_version_dot_escaped//+/\\+}"
                        # Regex needs to handle debian package version number format: https://www.systutorials.com/docs/linux/man/5-deb-version/
                        docker_version_regex="^(.+:)?${docker_version_dot_plus_escaped}([\\.\\+ ~:-]|$)"
                        set +e # Don't exit if finding version fails - will handle gracefully
                            cli_version_suffix="=$(apt-cache madison ${cli_package_name} | awk -F"|" '{print $2}' | sed -e 's/^[ \t]*//' | grep -E -m 1 "${docker_version_regex}")"
                            engine_version_suffix="=$(apt-cache madison ${engine_package_name} | awk -F"|" '{print $2}' | sed -e 's/^[ \t]*//' | grep -E -m 1 "${docker_version_regex}")"
                        set -e
                        if [ -z "${engine_version_suffix}" ] || [ "${engine_version_suffix}" = "=" ] || [ -z "${cli_version_suffix}" ] || [ "${cli_version_suffix}" = "=" ] ; then
                            err "No full or partial Docker / Moby version match found for \"${DOCKER_VERSION}\" on OS ${ID} ${VERSION_CODENAME} (${architecture}). Available versions:"
                            apt-cache madison ${cli_package_name} | awk -F"|" '{print $2}' | grep -oP '^(.+:)?\K.+'
                            exit 1
                        fi
                        ;;
                    rhel)
                         # For RHEL-based systems, use dnf/yum to find versions
                                docker_version_escaped="${DOCKER_VERSION//./\\.}"
                                set +e # Don't exit if finding version fails - will handle gracefully
                                    if [ "${USE_MOBY}" = "true" ]; then
                                        available_versions=$(${PKG_MGR_CMD} list --available moby-engine 2>/dev/null | grep -v "Available Packages" | awk '{print $2}' | grep -E "^${docker_version_escaped}" | head -1)
                                    else
                                        available_versions=$(${PKG_MGR_CMD} list --available docker-ce 2>/dev/null | grep -v "Available Packages" | awk '{print $2}' | grep -E "^${docker_version_escaped}" | head -1)
                                    fi
                                set -e
                                if [ -n "${available_versions}" ]; then
                                    engine_version_suffix="-${available_versions}"
                                    cli_version_suffix="-${available_versions}"
                                else
                                    echo "(*) Exact version ${DOCKER_VERSION} not found, using latest available"
                                    engine_version_suffix=""
                                    cli_version_suffix=""
                                fi
                                ;;
                        esac
                    fi

                    # Version matching for moby-buildx
                    if [ "${USE_MOBY}" = "true" ]; then
                        if [ "${MOBY_BUILDX_VERSION}" = "latest" ]; then
                            # Empty, meaning grab whatever "latest" is in apt repo
                            buildx_version_suffix=""
                        else
                            case ${ADJUSTED_ID} in
                                debian)
                            buildx_version_dot_escaped="${MOBY_BUILDX_VERSION//./\\.}"
                            buildx_version_dot_plus_escaped="${buildx_version_dot_escaped//+/\\+}"
                            buildx_version_regex="^(.+:)?${buildx_version_dot_plus_escaped}([\\.\\+ ~:-]|$)"
                            set +e
                                buildx_version_suffix="=$(apt-cache madison moby-buildx | awk -F"|" '{print $2}' | sed -e 's/^[ \t]*//' | grep -E -m 1 "${buildx_version_regex}")"
                            set -e
                            if [ -z "${buildx_version_suffix}" ] || [ "${buildx_version_suffix}" = "=" ]; then
                                err "No full or partial moby-buildx version match found for \"${MOBY_BUILDX_VERSION}\" on OS ${ID} ${VERSION_CODENAME} (${architecture}). Available versions:"
                                apt-cache madison moby-buildx | awk -F"|" '{print $2}' | grep -oP '^(.+:)?\K.+'
                                exit 1
                            fi
                            ;;
                                rhel)
                                    # For RHEL-based systems, try to find buildx version or use latest
                                    buildx_version_escaped="${MOBY_BUILDX_VERSION//./\\.}"
                                    set +e
                                    available_buildx=$(${PKG_MGR_CMD} list --available moby-buildx 2>/dev/null | grep -v "Available Packages" | awk '{print $2}' | grep -E "^${buildx_version_escaped}" | head -1)
                                    set -e
                                    if [ -n "${available_buildx}" ]; then
                                        buildx_version_suffix="-${available_buildx}"
                                    else
                                        echo "(*) Exact buildx version ${MOBY_BUILDX_VERSION} not found, using latest available"
                                        buildx_version_suffix=""
                                    fi
                                    ;;
                            esac
                            echo "buildx_version_suffix ${buildx_version_suffix}"
                        fi
                    fi

                    # Install Docker / Moby CLI if not already installed
                    if type docker > /dev/null 2>&1 && type dockerd > /dev/null 2>&1; then
                        echo "Docker / Moby CLI and Engine already installed."
                    else
                            case ${ADJUSTED_ID} in
                            debian)
                                if [ "${USE_MOBY}" = "true" ]; then
                                    # Install engine
                                    set +e # Handle error gracefully
                                        apt-get -y install --no-install-recommends moby-cli${cli_version_suffix} moby-buildx${buildx_version_suffix} moby-engine${engine_version_suffix}
                                        exit_code=$?
                                    set -e

                                    if [ ${exit_code} -ne 0 ]; then
                                        err "Packages for moby not available in OS ${ID} ${VERSION_CODENAME} (${architecture}). To resolve, either: (1) set feature option '\"moby\": false' , or (2) choose a compatible OS version (eg: 'ubuntu-24.04')."
                                        exit 1
                                    fi

                                    # Install compose
                                    apt-get -y install --no-install-recommends moby-compose || err "Package moby-compose (Docker Compose v2) not available for OS ${ID} ${VERSION_CODENAME} (${architecture}). Skipping."
                                else
                                    apt-get -y install --no-install-recommends docker-ce-cli${cli_version_suffix} docker-ce${engine_version_suffix}
                                    # Install compose
                                    apt-mark hold docker-ce docker-ce-cli
                                    apt-get -y install --no-install-recommends docker-compose-plugin || echo "(*) Package docker-compose-plugin (Docker Compose v2) not available for OS ${ID} ${VERSION_CODENAME} (${architecture}). Skipping."
                                fi
                                ;;
                            rhel)
                                if [ "${USE_MOBY}" = "true" ]; then
                                    set +e # Handle error gracefully
                                        ${PKG_MGR_CMD} -y install moby-cli${cli_version_suffix} moby-engine${engine_version_suffix}
                                        exit_code=$?
                                    set -e

                                    if [ ${exit_code} -ne 0 ]; then
                                        err "Packages for moby not available in OS ${ID} ${VERSION_CODENAME} (${architecture}). To resolve, either: (1) set feature option '\"moby\": false' , or (2) choose a compatible OS version."
                                        exit 1
                                    fi

                                    # Install compose
                                    if [ "${DOCKER_DASH_COMPOSE_VERSION}" != "none" ]; then
                                        ${PKG_MGR_CMD} -y install moby-compose || echo "(*) Package moby-compose not available for ${ID} ${VERSION_CODENAME} (${architecture}). Skipping."
                                    fi
                                else
                                                   # Special handling for Azure Linux Docker CE installation
                                    if [ "${ID}" = "azurelinux" ] || [ "${ID}" = "mariner" ]; then
                                        echo "(*) Installing Docker CE on Azure Linux (bypassing container-selinux dependency)..."

                                        # Use rpm with --force and --nodeps for Azure Linux
                                        set +e  # Don't exit on error for this section
                                        ${PKG_MGR_CMD} -y install docker-ce${cli_version_suffix} docker-ce-cli${engine_version_suffix} containerd.io
                                        install_result=$?
                                        set -e

                                        if [ $install_result -ne 0 ]; then
                                            echo "(*) Standard installation failed, trying manual installation..."

                                            echo "(*) Standard installation failed, trying manual installation..."

                                            # Create directory for downloading packages
                                            mkdir -p /tmp/docker-ce-install

                                            # Download packages manually using curl since tdnf doesn't support download
                                            echo "(*) Downloading Docker CE packages manually..."

                                            # Get the repository baseurl
                                            repo_baseurl="https://download.docker.com/linux/centos/9/x86_64/stable"

                                            # Download packages directly
                                            cd /tmp/docker-ce-install

                                            # Get package names with versions
                                            if [ -n "${cli_version_suffix}" ]; then
                                                docker_ce_version="${cli_version_suffix#-}"
                                                docker_cli_version="${engine_version_suffix#-}"
                                            else
                                                # Get latest version from repository
                                                docker_ce_version="latest"
                                            fi

                                            echo "(*) Attempting to download Docker CE packages from repository..."

                                            # Try to download latest packages if specific version fails
                                            if ! curl -fsSL "${repo_baseurl}/Packages/docker-ce-${docker_ce_version}.el9.x86_64.rpm" -o docker-ce.rpm 2>/dev/null; then
                                                # Fallback: try to get latest available version
                                                echo "(*) Specific version not found, trying latest..."
                                                latest_docker=$(curl -s "${repo_baseurl}/Packages/" | grep -o 'docker-ce-[0-9][^"]*\.el9\.x86_64\.rpm' | head -1)
                                                latest_cli=$(curl -s "${repo_baseurl}/Packages/" | grep -o 'docker-ce-cli-[0-9][^"]*\.el9\.x86_64\.rpm' | head -1)
                                                latest_containerd=$(curl -s "${repo_baseurl}/Packages/" | grep -o 'containerd\.io-[0-9][^"]*\.el9\.x86_64\.rpm' | head -1)

                                                if [ -n "${latest_docker}" ]; then
                                                    curl -fsSL "${repo_baseurl}/Packages/${latest_docker}" -o docker-ce.rpm
                                                    curl -fsSL "${repo_baseurl}/Packages/${latest_cli}" -o docker-ce-cli.rpm
                                                    curl -fsSL "${repo_baseurl}/Packages/${latest_containerd}" -o containerd.io.rpm
                                                else
                                                    echo "(*) ERROR: Could not find Docker CE packages in repository"
                                                    echo "(*) Please check repository configuration or use 'moby': true"
                                                    exit 1
                                                fi
                                            fi
                                            # Install systemd libraries required by Docker CE
                                            echo "(*) Installing systemd libraries required by Docker CE..."
                                            ${PKG_MGR_CMD} -y install systemd-libs || ${PKG_MGR_CMD} -y install systemd-devel || {
                                                echo "(*) WARNING: Could not install systemd libraries"
                                                echo "(*) Docker may fail to start without these"
                                            }

                                            # Install with rpm --force --nodeps
                                            echo "(*) Installing Docker CE packages with dependency override..."
                                            rpm -Uvh --force --nodeps *.rpm

                                            # Cleanup
                                            cd /
                                            rm -rf /tmp/docker-ce-install

                                            echo "(*) Docker CE installation completed with dependency bypass"
                                            echo "(*) Note: Some SELinux functionality may be limited without container-selinux"
                                        fi
                                    else
                                        # Standard installation for other RHEL-based systems
                                        ${PKG_MGR_CMD} -y install docker-ce${cli_version_suffix} docker-ce-cli${engine_version_suffix} containerd.io
                                    fi
                                    # Install compose
                                    if [ "${DOCKER_DASH_COMPOSE_VERSION}" != "none" ]; then
                                        ${PKG_MGR_CMD} -y install docker-compose-plugin || echo "(*) Package docker-compose-plugin not available for ${ID} ${VERSION_CODENAME} (${architecture}). Skipping."
                                    fi
                                fi
                                ;;
                        esac
                    fi

                    echo "Finished installing docker / moby!"

                    docker_home="/usr/libexec/docker"
                    cli_plugins_dir="${docker_home}/cli-plugins"

                    # fallback for docker-compose
                    fallback_compose(){
                        local url=$1
                        local repo_url=$(get_github_api_repo_url "$url")
                        echo -e "\n(!) Failed to fetch the latest artifacts for docker-compose v${compose_version}..."
                        get_previous_version "${url}" "${repo_url}" compose_version
                        echo -e "\nAttempting to install v${compose_version}"
                        curl -fsSL "https://github.com/docker/compose/releases/download/v${compose_version}/docker-compose-linux-${target_compose_arch}" -o ${docker_compose_path}
                    }

                    # If 'docker-compose' command is to be included
                    if [ "${DOCKER_DASH_COMPOSE_VERSION}" != "none" ]; then
                        case "${architecture}" in
                        amd64|x86_64) target_compose_arch=x86_64 ;;
                        arm64|aarch64) target_compose_arch=aarch64 ;;
                        *)
                            echo "(!) Docker in docker does not support machine architecture '$architecture'. Please use an x86-64 or ARM64 machine."
                            exit 1
                        esac

                        docker_compose_path="/usr/local/bin/docker-compose"
                        if [ "${DOCKER_DASH_COMPOSE_VERSION}" = "v1" ]; then
                            err "The final Compose V1 release, version 1.29.2, was May 10, 2021. These packages haven't received any security updates since then. Use at your own risk."
                            INSTALL_DOCKER_COMPOSE_SWITCH="false"

                            if [ "${target_compose_arch}" = "x86_64" ]; then
                                echo "(*) Installing docker compose v1..."
                                curl -fsSL "https://github.com/docker/compose/releases/download/1.29.2/docker-compose-Linux-x86_64" -o ${docker_compose_path}
                                chmod +x ${docker_compose_path}

                                # Download the SHA256 checksum
                                DOCKER_COMPOSE_SHA256="$(curl -sSL "https://github.com/docker/compose/releases/download/1.29.2/docker-compose-Linux-x86_64.sha256" | awk '{print $1}')"
                                echo "${DOCKER_COMPOSE_SHA256}  ${docker_compose_path}" > docker-compose.sha256sum
                                sha256sum -c docker-compose.sha256sum --ignore-missing
                            elif [ "${VERSION_CODENAME}" = "bookworm" ]; then
                                err "Docker compose v1 is unavailable for 'bookworm' on Arm64. Kindly switch to use v2"
                                exit 1
                            else
                                # Use pip to get a version that runs on this architecture
                                check_packages python3-minimal python3-pip libffi-dev python3-venv
                                echo "(*) Installing docker compose v1 via pip..."
                                export PYTHONUSERBASE=/usr/local
                                pip3 install --disable-pip-version-check --no-cache-dir --user "Cython<3.0" pyyaml wheel docker-compose --no-build-isolation
                            fi
                        else
                            compose_version=${DOCKER_DASH_COMPOSE_VERSION#v}
                            docker_compose_url="https://github.com/docker/compose"
                            find_version_from_git_tags compose_version "$docker_compose_url" "tags/v"
                            echo "(*) Installing docker-compose ${compose_version}..."
                            curl -fsSL "https://github.com/docker/compose/releases/download/v${compose_version}/docker-compose-linux-${target_compose_arch}" -o ${docker_compose_path} || {
                                     echo -e "\n(!) Failed to fetch the latest artifacts for docker-compose v${compose_version}..."
                                     fallback_compose "$docker_compose_url"
                            }

                            chmod +x ${docker_compose_path}

                            # Download the SHA256 checksum
                            DOCKER_COMPOSE_SHA256="$(curl -sSL "https://github.com/docker/compose/releases/download/v${compose_version}/docker-compose-linux-${target_compose_arch}.sha256" | awk '{print $1}')"
                            echo "${DOCKER_COMPOSE_SHA256}  ${docker_compose_path}" > docker-compose.sha256sum
                            sha256sum -c docker-compose.sha256sum --ignore-missing

                            mkdir -p ${cli_plugins_dir}
                            cp ${docker_compose_path} ${cli_plugins_dir}
                        fi
                    fi

                    # fallback method for compose-switch
                    fallback_compose-switch() {
                        local url=$1
                        local repo_url=$(get_github_api_repo_url "$url")
                        echo -e "\n(!) Failed to fetch the latest artifacts for compose-switch v${compose_switch_version}..."
                        get_previous_version "$url" "$repo_url" compose_switch_version
                        echo -e "\nAttempting to install v${compose_switch_version}"
                        curl -fsSL "https://github.com/docker/compose-switch/releases/download/v${compose_switch_version}/docker-compose-linux-${target_switch_arch}" -o /usr/local/bin/compose-switch
                    }
                    # Install docker-compose switch if not already installed - https://github.com/docker/compose-switch#manual-installation
                    if [ "${INSTALL_DOCKER_COMPOSE_SWITCH}" = "true" ] && ! type compose-switch > /dev/null 2>&1; then
                        if type docker-compose > /dev/null 2>&1; then
                            echo "(*) Installing compose-switch..."
                            current_compose_path="$(command -v docker-compose)"
                            target_compose_path="$(dirname "${current_compose_path}")/docker-compose-v1"
                            compose_switch_version="latest"
                            compose_switch_url="https://github.com/docker/compose-switch"
                            # Try to get latest version, fallback to known stable version if GitHub API fails
                            set +e
                            find_version_from_git_tags compose_switch_version "$compose_switch_url"
                            if [ $? -ne 0 ] || [ -z "${compose_switch_version}" ] || [ "${compose_switch_version}" = "latest" ]; then
                                echo "(*) GitHub API rate limited or failed, using fallback method"
                                fallback_compose-switch "$compose_switch_url"
                            fi
                            set -e

                            # Map architecture for compose-switch downloads
                            case "${architecture}" in
                                amd64|x86_64) target_switch_arch=amd64 ;;
                                arm64|aarch64) target_switch_arch=arm64 ;;
                                *) target_switch_arch=${architecture} ;;
                            esac
                            curl -fsSL "https://github.com/docker/compose-switch/releases/download/v${compose_switch_version}/docker-compose-linux-${target_switch_arch}" -o /usr/local/bin/compose-switch || fallback_compose-switch "$compose_switch_url"
                            chmod +x /usr/local/bin/compose-switch
                            # TODO: Verify checksum once available: https://github.com/docker/compose-switch/issues/11
                            # Setup v1 CLI as alternative in addition to compose-switch (which maps to v2)
                            mv "${current_compose_path}" "${target_compose_path}"
                            update-alternatives --install ${docker_compose_path} docker-compose /usr/local/bin/compose-switch 99
                            update-alternatives --install ${docker_compose_path} docker-compose "${target_compose_path}" 1
                        else
                            err "Skipping installation of compose-switch as docker compose is unavailable..."
                        fi
                    fi

                    # If init file already exists, exit
                    if [ -f "/usr/local/share/docker-init.sh" ]; then
                        echo "/usr/local/share/docker-init.sh already exists, so exiting."
                        # Clean up
                        rm -rf /var/lib/apt/lists/*
                        exit 0
                    fi
                    echo "docker-init doesn't exist, adding..."

                    if ! cat /etc/group | grep -e "^docker:" > /dev/null 2>&1; then
                            groupadd -r docker
                    fi

                    usermod -aG docker ${USERNAME}

                    # fallback for docker/buildx
                    fallback_buildx() {
                        local url=$1
                        local repo_url=$(get_github_api_repo_url "$url")
                        echo -e "\n(!) Failed to fetch the latest artifacts for docker buildx v${buildx_version}..."
                        get_previous_version "$url" "$repo_url" buildx_version
                        buildx_file_name="buildx-v${buildx_version}.linux-${target_buildx_arch}"
                        echo -e "\nAttempting to install v${buildx_version}"
                        wget https://github.com/docker/buildx/releases/download/v${buildx_version}/${buildx_file_name}
                    }

                    if [ "${INSTALL_DOCKER_BUILDX}" = "true" ]; then
                        buildx_version="latest"
                        docker_buildx_url="https://github.com/docker/buildx"
                        find_version_from_git_tags buildx_version "$docker_buildx_url" "refs/tags/v"
                        echo "(*) Installing buildx ${buildx_version}..."

                          # Map architecture for buildx downloads
                        case "${architecture}" in
                            amd64|x86_64) target_buildx_arch=amd64 ;;
                            arm64|aarch64) target_buildx_arch=arm64 ;;
                            *) target_buildx_arch=${architecture} ;;
                        esac

                        buildx_file_name="buildx-v${buildx_version}.linux-${target_buildx_arch}"

                        cd /tmp
                        wget https://github.com/docker/buildx/releases/download/v${buildx_version}/${buildx_file_name} || fallback_buildx "$docker_buildx_url"

                        docker_home="/usr/libexec/docker"
                        cli_plugins_dir="${docker_home}/cli-plugins"

                        mkdir -p ${cli_plugins_dir}
                        mv ${buildx_file_name} ${cli_plugins_dir}/docker-buildx
                        chmod +x ${cli_plugins_dir}/docker-buildx

                        chown -R "${USERNAME}:docker" "${docker_home}"
                        chmod -R g+r+w "${docker_home}"
                        find "${docker_home}" -type d -print0 | xargs -n 1 -0 chmod g+s
                    fi

                    DOCKER_DEFAULT_IP6_TABLES=""
                    if [ "$DISABLE_IP6_TABLES" == true ]; then
                        requested_version=""
                        # checking whether the version requested either is in semver format or just a number denoting the major version
                        # and, extracting the major version number out of the two scenarios
                        semver_regex="^(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)\.(0|[1-9][0-9]*)(-([0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*))?(\+([0-9A-Za-z-]+(\.[0-9A-Za-z-]+)*))?$"
                        if echo "$DOCKER_VERSION" | grep -Eq $semver_regex; then
                            requested_version=$(echo $DOCKER_VERSION | cut -d. -f1)
                        elif echo "$DOCKER_VERSION" | grep -Eq "^[1-9][0-9]*$"; then
                            requested_version=$DOCKER_VERSION
                        fi
                        if [ "$DOCKER_VERSION" = "latest" ] || [[ -n "$requested_version" && "$requested_version" -ge 27 ]] ; then
                            DOCKER_DEFAULT_IP6_TABLES="--ip6tables=false"
                            echo "(!) As requested, passing '${DOCKER_DEFAULT_IP6_TABLES}'"
                        fi
                    fi

                    if [ ! -d /usr/local/share ]; then
                        mkdir -p /usr/local/share
                    fi

                    tee /usr/local/share/docker-init.sh > /dev/null \
                    << EOF
                    #!/bin/sh
                    #-------------------------------------------------------------------------------------------------------------
                    # Copyright (c) Microsoft Corporation. All rights reserved.
                    # Licensed under the MIT License. See https://go.microsoft.com/fwlink/?linkid=2090316 for license information.
                    #-------------------------------------------------------------------------------------------------------------

                    set -e

                    AZURE_DNS_AUTO_DETECTION=${AZURE_DNS_AUTO_DETECTION}
                    DOCKER_DEFAULT_ADDRESS_POOL=${DOCKER_DEFAULT_ADDRESS_POOL}
                    DOCKER_DEFAULT_IP6_TABLES=${DOCKER_DEFAULT_IP6_TABLES}
                    EOF

                    tee -a /usr/local/share/docker-init.sh > /dev/null \
                    << 'EOF'
                    dockerd_start="AZURE_DNS_AUTO_DETECTION=${AZURE_DNS_AUTO_DETECTION} DOCKER_DEFAULT_ADDRESS_POOL=${DOCKER_DEFAULT_ADDRESS_POOL} DOCKER_DEFAULT_IP6_TABLES=${DOCKER_DEFAULT_IP6_TABLES} $(cat << 'INNEREOF'
                        # explicitly remove dockerd and containerd PID file to ensure that it can start properly if it was stopped uncleanly
                        find /run /var/run -iname 'docker*.pid' -delete || :
                        find /run /var/run -iname 'container*.pid' -delete || :

                        # -- Start: dind wrapper script --
                        # Maintained: https://github.com/moby/moby/blob/master/hack/dind

                        export container=docker

                        if [ -d /sys/kernel/security ] && ! mountpoint -q /sys/kernel/security; then
                            mount -t securityfs none /sys/kernel/security || {
                                echo >&2 'Could not mount /sys/kernel/security.'
                                echo >&2 'AppArmor detection and --privileged mode might break.'
                            }
                        fi

                        # Mount /tmp (conditionally)
                        if ! mountpoint -q /tmp; then
                            mount -t tmpfs none /tmp
                        fi

                        set_cgroup_nesting()
                        {
                            # cgroup v2: enable nesting
                            if [ -f /sys/fs/cgroup/cgroup.controllers ]; then
                                # move the processes from the root group to the /init group,
                                # otherwise writing subtree_control fails with EBUSY.
                                # An error during moving non-existent process (i.e., "cat") is ignored.
                                mkdir -p /sys/fs/cgroup/init
                                xargs -rn1 < /sys/fs/cgroup/cgroup.procs > /sys/fs/cgroup/init/cgroup.procs || :
                                # enable controllers
                                sed -e 's/ / +/g' -e 's/^/+/' < /sys/fs/cgroup/cgroup.controllers \
                                    > /sys/fs/cgroup/cgroup.subtree_control
                            fi
                        }

                        # Set cgroup nesting, retrying if necessary
                        retry_cgroup_nesting=0

                        until [ "${retry_cgroup_nesting}" -eq "5" ];
                        do
                            set +e
                                set_cgroup_nesting

                                if [ $? -ne 0 ]; then
                                    echo "(*) cgroup v2: Failed to enable nesting, retrying..."
                                else
                                    break
                                fi

                                retry_cgroup_nesting=`expr $retry_cgroup_nesting + 1`
                            set -e
                        done

                        # -- End: dind wrapper script --

                        # Handle DNS
                        set +e
                            cat /etc/resolv.conf | grep -i 'internal.cloudapp.net' > /dev/null 2>&1
                            if [ $? -eq 0 ] && [ "${AZURE_DNS_AUTO_DETECTION}" = "true" ]
                            then
                                echo "Setting dockerd Azure DNS."
                                CUSTOMDNS="--dns 168.63.129.16"
                            else
                                echo "Not setting dockerd DNS manually."
                                CUSTOMDNS=""
                            fi
                        set -e

                        if [ -z "$DOCKER_DEFAULT_ADDRESS_POOL" ]
                        then
                            DEFAULT_ADDRESS_POOL=""
                        else
                            DEFAULT_ADDRESS_POOL="--default-address-pool $DOCKER_DEFAULT_ADDRESS_POOL"
                        fi

                        # Start docker/moby engine
                        ( dockerd $CUSTOMDNS $DEFAULT_ADDRESS_POOL $DOCKER_DEFAULT_IP6_TABLES > /tmp/dockerd.log 2>&1 ) &
                    INNEREOF
                    )"

                    sudo_if() {
                        COMMAND="$*"

                        if [ "$(id -u)" -ne 0 ]; then
                            sudo $COMMAND
                        else
                            $COMMAND
                        fi
                    }

                    retry_docker_start_count=0
                    docker_ok="false"

                    until [ "${docker_ok}" = "true"  ] || [ "${retry_docker_start_count}" -eq "5" ];
                    do
                        # Start using sudo if not invoked as root
                        if [ "$(id -u)" -ne 0 ]; then
                            sudo /bin/sh -c "${dockerd_start}"
                        else
                            eval "${dockerd_start}"
                        fi

                        retry_count=0
                        until [ "${docker_ok}" = "true"  ] || [ "${retry_count}" -eq "5" ];
                        do
                            sleep 1s
                            set +e
                                docker info > /dev/null 2>&1 && docker_ok="true"
                            set -e

                            retry_count=`expr $retry_count + 1`
                        done

                        if [ "${docker_ok}" != "true" ] && [ "${retry_docker_start_count}" != "4" ]; then
                            echo "(*) Failed to start docker, retrying..."
                            set +e
                                sudo_if pkill dockerd
                                sudo_if pkill containerd
                            set -e
                        fi

                        retry_docker_start_count=`expr $retry_docker_start_count + 1`
                    done

                    # Execute whatever commands were passed in (if any). This allows us
                    # to set this script to ENTRYPOINT while still executing the default CMD.
                    exec "$@"
                    EOF

                    chmod +x /usr/local/share/docker-init.sh
                    chown ${USERNAME}:root /usr/local/share/docker-init.sh

                    # Clean up
                    rm -rf /var/lib/apt/lists/*

                    echo 'docker-in-docker-debian script has completed!'"#),
            ]).await;

            return Ok(http::Response::builder()
                .status(200)
                .body(AsyncBody::from(response))
                .unwrap());
        }
        if parts.uri.path() == "/v2/devcontainers/features/go/manifests/1" {
            let response = r#"
                    {
                        "schemaVersion": 2,
                        "mediaType": "application/vnd.oci.image.manifest.v1+json",
                        "config": {
                            "mediaType": "application/vnd.devcontainers",
                            "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
                            "size": 2
                        },
                        "layers": [
                            {
                                "mediaType": "application/vnd.devcontainers.layer.v1+tar",
                                "digest": "sha256:eadd8a4757ee8ea6c1bc0aae22da49b7e5f2f1e32a87a5eac3cadeb7d2ccdad1",
                                "size": 20992,
                                "annotations": {
                                    "org.opencontainers.image.title": "devcontainer-feature-go.tgz"
                                }
                            }
                        ],
                        "annotations": {
                            "dev.containers.metadata": "{\"id\":\"go\",\"version\":\"1.3.3\",\"name\":\"Go\",\"documentationURL\":\"https://github.com/devcontainers/features/tree/main/src/go\",\"description\":\"Installs Go and common Go utilities. Auto-detects latest version and installs needed dependencies.\",\"options\":{\"version\":{\"type\":\"string\",\"proposals\":[\"latest\",\"none\",\"1.24\",\"1.23\"],\"default\":\"latest\",\"description\":\"Select or enter a Go version to install\"},\"golangciLintVersion\":{\"type\":\"string\",\"default\":\"latest\",\"description\":\"Version of golangci-lint to install\"}},\"init\":true,\"customizations\":{\"vscode\":{\"extensions\":[\"golang.Go\"],\"settings\":{\"github.copilot.chat.codeGeneration.instructions\":[{\"text\":\"This dev container includes Go and common Go utilities pre-installed and available on the `PATH`, along with the Go language extension for Go development.\"}]}}},\"containerEnv\":{\"GOROOT\":\"/usr/local/go\",\"GOPATH\":\"/go\",\"PATH\":\"/usr/local/go/bin:/go/bin:${PATH}\"},\"capAdd\":[\"SYS_PTRACE\"],\"securityOpt\":[\"seccomp=unconfined\"],\"installsAfter\":[\"ghcr.io/devcontainers/features/common-utils\"]}",
                            "com.github.package.type": "devcontainer_feature"
                        }
                    }
                    "#;

            return Ok(http::Response::builder()
                .status(200)
                .body(http_client::AsyncBody::from(response))
                .unwrap());
        }
        if parts.uri.path()
            == "/v2/devcontainers/features/go/blobs/sha256:eadd8a4757ee8ea6c1bc0aae22da49b7e5f2f1e32a87a5eac3cadeb7d2ccdad1"
        {
            let response = build_tarball(vec![
                ("./devcontainer-feature.json", r#"
                        {
                            "id": "go",
                            "version": "1.3.3",
                            "name": "Go",
                            "documentationURL": "https://github.com/devcontainers/features/tree/main/src/go",
                            "description": "Installs Go and common Go utilities. Auto-detects latest version and installs needed dependencies.",
                            "options": {
                                "version": {
                                    "type": "string",
                                    "proposals": [
                                        "latest",
                                        "none",
                                        "1.24",
                                        "1.23"
                                    ],
                                    "default": "latest",
                                    "description": "Select or enter a Go version to install"
                                },
                                "golangciLintVersion": {
                                    "type": "string",
                                    "default": "latest",
                                    "description": "Version of golangci-lint to install"
                                }
                            },
                            "init": true,
                            "customizations": {
                                "vscode": {
                                    "extensions": [
                                        "golang.Go"
                                    ],
                                    "settings": {
                                        "github.copilot.chat.codeGeneration.instructions": [
                                            {
                                                "text": "This dev container includes Go and common Go utilities pre-installed and available on the `PATH`, along with the Go language extension for Go development."
                                            }
                                        ]
                                    }
                                }
                            },
                            "containerEnv": {
                                "GOROOT": "/usr/local/go",
                                "GOPATH": "/go",
                                "PATH": "/usr/local/go/bin:/go/bin:${PATH}"
                            },
                            "capAdd": [
                                "SYS_PTRACE"
                            ],
                            "securityOpt": [
                                "seccomp=unconfined"
                            ],
                            "installsAfter": [
                                "ghcr.io/devcontainers/features/common-utils"
                            ]
                        }
                        "#),
                ("./install.sh", r#"
                    #!/usr/bin/env bash
                    #-------------------------------------------------------------------------------------------------------------
                    # Copyright (c) Microsoft Corporation. All rights reserved.
                    # Licensed under the MIT License. See https://go.microsoft.com/fwlink/?linkid=2090316 for license information
                    #-------------------------------------------------------------------------------------------------------------
                    #
                    # Docs: https://github.com/microsoft/vscode-dev-containers/blob/main/script-library/docs/go.md
                    # Maintainer: The VS Code and Codespaces Teams

                    TARGET_GO_VERSION="${VERSION:-"latest"}"
                    GOLANGCILINT_VERSION="${GOLANGCILINTVERSION:-"latest"}"

                    TARGET_GOROOT="${TARGET_GOROOT:-"/usr/local/go"}"
                    TARGET_GOPATH="${TARGET_GOPATH:-"/go"}"
                    USERNAME="${USERNAME:-"${_REMOTE_USER:-"automatic"}"}"
                    INSTALL_GO_TOOLS="${INSTALL_GO_TOOLS:-"true"}"

                    # https://www.google.com/linuxrepositories/
                    GO_GPG_KEY_URI="https://dl.google.com/linux/linux_signing_key.pub"

                    set -e

                    if [ "$(id -u)" -ne 0 ]; then
                        echo -e 'Script must be run as root. Use sudo, su, or add "USER root" to your Dockerfile before running this script.'
                        exit 1
                    fi

                    # Bring in ID, ID_LIKE, VERSION_ID, VERSION_CODENAME
                    . /etc/os-release
                    # Get an adjusted ID independent of distro variants
                    MAJOR_VERSION_ID=$(echo ${VERSION_ID} | cut -d . -f 1)
                    if [ "${ID}" = "debian" ] || [ "${ID_LIKE}" = "debian" ]; then
                        ADJUSTED_ID="debian"
                    elif [[ "${ID}" = "rhel" || "${ID}" = "fedora" || "${ID}" = "mariner" || "${ID_LIKE}" = *"rhel"* || "${ID_LIKE}" = *"fedora"* || "${ID_LIKE}" = *"mariner"* ]]; then
                        ADJUSTED_ID="rhel"
                        if [[ "${ID}" = "rhel" ]] || [[ "${ID}" = *"alma"* ]] || [[ "${ID}" = *"rocky"* ]]; then
                            VERSION_CODENAME="rhel${MAJOR_VERSION_ID}"
                        else
                            VERSION_CODENAME="${ID}${MAJOR_VERSION_ID}"
                        fi
                    else
                        echo "Linux distro ${ID} not supported."
                        exit 1
                    fi

                    if [ "${ADJUSTED_ID}" = "rhel" ] && [ "${VERSION_CODENAME-}" = "centos7" ]; then
                        # As of 1 July 2024, mirrorlist.centos.org no longer exists.
                        # Update the repo files to reference vault.centos.org.
                        sed -i s/mirror.centos.org/vault.centos.org/g /etc/yum.repos.d/*.repo
                        sed -i s/^#.*baseurl=http/baseurl=http/g /etc/yum.repos.d/*.repo
                        sed -i s/^mirrorlist=http/#mirrorlist=http/g /etc/yum.repos.d/*.repo
                    fi

                    # Setup INSTALL_CMD & PKG_MGR_CMD
                    if type apt-get > /dev/null 2>&1; then
                        PKG_MGR_CMD=apt-get
                        INSTALL_CMD="${PKG_MGR_CMD} -y install --no-install-recommends"
                    elif type microdnf > /dev/null 2>&1; then
                        PKG_MGR_CMD=microdnf
                        INSTALL_CMD="${PKG_MGR_CMD} ${INSTALL_CMD_ADDL_REPOS} -y install --refresh --best --nodocs --noplugins --setopt=install_weak_deps=0"
                    elif type dnf > /dev/null 2>&1; then
                        PKG_MGR_CMD=dnf
                        INSTALL_CMD="${PKG_MGR_CMD} ${INSTALL_CMD_ADDL_REPOS} -y install --refresh --best --nodocs --noplugins --setopt=install_weak_deps=0"
                    else
                        PKG_MGR_CMD=yum
                        INSTALL_CMD="${PKG_MGR_CMD} ${INSTALL_CMD_ADDL_REPOS} -y install --noplugins --setopt=install_weak_deps=0"
                    fi

                    # Clean up
                    clean_up() {
                        case ${ADJUSTED_ID} in
                            debian)
                                rm -rf /var/lib/apt/lists/*
                                ;;
                            rhel)
                                rm -rf /var/cache/dnf/* /var/cache/yum/*
                                rm -rf /tmp/yum.log
                                rm -rf ${GPG_INSTALL_PATH}
                                ;;
                        esac
                    }
                    clean_up


                    # Figure out correct version of a three part version number is not passed
                    find_version_from_git_tags() {
                        local variable_name=$1
                        local requested_version=${!variable_name}
                        if [ "${requested_version}" = "none" ]; then return; fi
                        local repository=$2
                        local prefix=${3:-"tags/v"}
                        local separator=${4:-"."}
                        local last_part_optional=${5:-"false"}
                        if [ "$(echo "${requested_version}" | grep -o "." | wc -l)" != "2" ]; then
                            local escaped_separator=${separator//./\\.}
                            local last_part
                            if [ "${last_part_optional}" = "true" ]; then
                                last_part="(${escaped_separator}[0-9]+)?"
                            else
                                last_part="${escaped_separator}[0-9]+"
                            fi
                            local regex="${prefix}\\K[0-9]+${escaped_separator}[0-9]+${last_part}$"
                            local version_list="$(git ls-remote --tags ${repository} | grep -oP "${regex}" | tr -d ' ' | tr "${separator}" "." | sort -rV)"
                            if [ "${requested_version}" = "latest" ] || [ "${requested_version}" = "current" ] || [ "${requested_version}" = "lts" ]; then
                                declare -g ${variable_name}="$(echo "${version_list}" | head -n 1)"
                            else
                                set +e
                                declare -g ${variable_name}="$(echo "${version_list}" | grep -E -m 1 "^${requested_version//./\\.}([\\.\\s]|$)")"
                                set -e
                            fi
                        fi
                        if [ -z "${!variable_name}" ] || ! echo "${version_list}" | grep "^${!variable_name//./\\.}$" > /dev/null 2>&1; then
                            echo -e "Invalid ${variable_name} value: ${requested_version}\nValid values:\n${version_list}" >&2
                            exit 1
                        fi
                        echo "${variable_name}=${!variable_name}"
                    }

                    pkg_mgr_update() {
                        case $ADJUSTED_ID in
                            debian)
                                if [ "$(find /var/lib/apt/lists/* | wc -l)" = "0" ]; then
                                    echo "Running apt-get update..."
                                    ${PKG_MGR_CMD} update -y
                                fi
                                ;;
                            rhel)
                                if [ ${PKG_MGR_CMD} = "microdnf" ]; then
                                    if [ "$(ls /var/cache/yum/* 2>/dev/null | wc -l)" = 0 ]; then
                                        echo "Running ${PKG_MGR_CMD} makecache ..."
                                        ${PKG_MGR_CMD} makecache
                                    fi
                                else
                                    if [ "$(ls /var/cache/${PKG_MGR_CMD}/* 2>/dev/null | wc -l)" = 0 ]; then
                                        echo "Running ${PKG_MGR_CMD} check-update ..."
                                        set +e
                                        ${PKG_MGR_CMD} check-update
                                        rc=$?
                                        if [ $rc != 0 ] && [ $rc != 100 ]; then
                                            exit 1
                                        fi
                                        set -e
                                    fi
                                fi
                                ;;
                        esac
                    }

                    # Checks if packages are installed and installs them if not
                    check_packages() {
                        case ${ADJUSTED_ID} in
                            debian)
                                if ! dpkg -s "$@" > /dev/null 2>&1; then
                                    pkg_mgr_update
                                    ${INSTALL_CMD} "$@"
                                fi
                                ;;
                            rhel)
                                if ! rpm -q "$@" > /dev/null 2>&1; then
                                    pkg_mgr_update
                                    ${INSTALL_CMD} "$@"
                                fi
                                ;;
                        esac
                    }

                    # Ensure that login shells get the correct path if the user updated the PATH using ENV.
                    rm -f /etc/profile.d/00-restore-env.sh
                    echo "export PATH=${PATH//$(sh -lc 'echo $PATH')/\$PATH}" > /etc/profile.d/00-restore-env.sh
                    chmod +x /etc/profile.d/00-restore-env.sh

                    # Some distributions do not install awk by default (e.g. Mariner)
                    if ! type awk >/dev/null 2>&1; then
                        check_packages awk
                    fi

                    # Determine the appropriate non-root user
                    if [ "${USERNAME}" = "auto" ] || [ "${USERNAME}" = "automatic" ]; then
                        USERNAME=""
                        POSSIBLE_USERS=("vscode" "node" "codespace" "$(awk -v val=1000 -F ":" '$3==val{print $1}' /etc/passwd)")
                        for CURRENT_USER in "${POSSIBLE_USERS[@]}"; do
                            if id -u ${CURRENT_USER} > /dev/null 2>&1; then
                                USERNAME=${CURRENT_USER}
                                break
                            fi
                        done
                        if [ "${USERNAME}" = "" ]; then
                            USERNAME=root
                        fi
                    elif [ "${USERNAME}" = "none" ] || ! id -u ${USERNAME} > /dev/null 2>&1; then
                        USERNAME=root
                    fi

                    export DEBIAN_FRONTEND=noninteractive

                    check_packages ca-certificates gnupg2 tar gcc make pkg-config

                    if [ $ADJUSTED_ID = "debian" ]; then
                        check_packages g++ libc6-dev
                    else
                        check_packages gcc-c++ glibc-devel
                    fi
                    # Install curl, git, other dependencies if missing
                    if ! type curl > /dev/null 2>&1; then
                        check_packages curl
                    fi
                    if ! type git > /dev/null 2>&1; then
                        check_packages git
                    fi
                    # Some systems, e.g. Mariner, still a few more packages
                    if ! type as > /dev/null 2>&1; then
                        check_packages binutils
                    fi
                    if ! [ -f /usr/include/linux/errno.h ]; then
                        check_packages kernel-headers
                    fi
                    # Minimal RHEL install may need findutils installed
                    if ! [ -f /usr/bin/find ]; then
                        check_packages findutils
                    fi

                    # Get closest match for version number specified
                    find_version_from_git_tags TARGET_GO_VERSION "https://go.googlesource.com/go" "tags/go" "." "true"

                    architecture="$(uname -m)"
                    case $architecture in
                        x86_64) architecture="amd64";;
                        aarch64 | armv8*) architecture="arm64";;
                        aarch32 | armv7* | armvhf*) architecture="armv6l";;
                        i?86) architecture="386";;
                        *) echo "(!) Architecture $architecture unsupported"; exit 1 ;;
                    esac

                    # Install Go
                    umask 0002
                    if ! cat /etc/group | grep -e "^golang:" > /dev/null 2>&1; then
                        groupadd -r golang
                    fi
                    usermod -a -G golang "${USERNAME}"
                    mkdir -p "${TARGET_GOROOT}" "${TARGET_GOPATH}"

                    if [[ "${TARGET_GO_VERSION}" != "none" ]] && [[ "$(go version 2>/dev/null)" != *"${TARGET_GO_VERSION}"* ]]; then
                        # Use a temporary location for gpg keys to avoid polluting image
                        export GNUPGHOME="/tmp/tmp-gnupg"
                        mkdir -p ${GNUPGHOME}
                        chmod 700 ${GNUPGHOME}
                        curl -sSL -o /tmp/tmp-gnupg/golang_key "${GO_GPG_KEY_URI}"
                        gpg -q --import /tmp/tmp-gnupg/golang_key
                        echo "Downloading Go ${TARGET_GO_VERSION}..."
                        set +e
                        curl -fsSL -o /tmp/go.tar.gz "https://golang.org/dl/go${TARGET_GO_VERSION}.linux-${architecture}.tar.gz"
                        exit_code=$?
                        set -e
                        if [ "$exit_code" != "0" ]; then
                            echo "(!) Download failed."
                            # Try one break fix version number less if we get a failure. Use "set +e" since "set -e" can cause failures in valid scenarios.
                            set +e
                            major="$(echo "${TARGET_GO_VERSION}" | grep -oE '^[0-9]+' || echo '')"
                            minor="$(echo "${TARGET_GO_VERSION}" | grep -oP '^[0-9]+\.\K[0-9]+' || echo '')"
                            breakfix="$(echo "${TARGET_GO_VERSION}" | grep -oP '^[0-9]+\.[0-9]+\.\K[0-9]+' 2>/dev/null || echo '')"
                            # Handle Go's odd version pattern where "0" releases omit the last part
                            if [ "${breakfix}" = "" ] || [ "${breakfix}" = "0" ]; then
                                ((minor=minor-1))
                                TARGET_GO_VERSION="${major}.${minor}"
                                # Look for latest version from previous minor release
                                find_version_from_git_tags TARGET_GO_VERSION "https://go.googlesource.com/go" "tags/go" "." "true"
                            else
                                ((breakfix=breakfix-1))
                                if [ "${breakfix}" = "0" ]; then
                                    TARGET_GO_VERSION="${major}.${minor}"
                                else
                                    TARGET_GO_VERSION="${major}.${minor}.${breakfix}"
                                fi
                            fi
                            set -e
                            echo "Trying ${TARGET_GO_VERSION}..."
                            curl -fsSL -o /tmp/go.tar.gz "https://golang.org/dl/go${TARGET_GO_VERSION}.linux-${architecture}.tar.gz"
                        fi
                        curl -fsSL -o /tmp/go.tar.gz.asc "https://golang.org/dl/go${TARGET_GO_VERSION}.linux-${architecture}.tar.gz.asc"
                        gpg --verify /tmp/go.tar.gz.asc /tmp/go.tar.gz
                        echo "Extracting Go ${TARGET_GO_VERSION}..."
                        tar -xzf /tmp/go.tar.gz -C "${TARGET_GOROOT}" --strip-components=1
                        rm -rf /tmp/go.tar.gz /tmp/go.tar.gz.asc /tmp/tmp-gnupg
                    else
                        echo "(!) Go is already installed with version ${TARGET_GO_VERSION}. Skipping."
                    fi

                    # Install Go tools that are isImportant && !replacedByGopls based on
                    # https://github.com/golang/vscode-go/blob/v0.38.0/src/goToolsInformation.ts
                    GO_TOOLS="\
                        golang.org/x/tools/gopls@latest \
                        honnef.co/go/tools/cmd/staticcheck@latest \
                        golang.org/x/lint/golint@latest \
                        github.com/mgechev/revive@latest \
                        github.com/go-delve/delve/cmd/dlv@latest \
                        github.com/fatih/gomodifytags@latest \
                        github.com/haya14busa/goplay/cmd/goplay@latest \
                        github.com/cweill/gotests/gotests@latest \
                        github.com/josharian/impl@latest"

                    if [ "${INSTALL_GO_TOOLS}" = "true" ]; then
                        echo "Installing common Go tools..."
                        export PATH=${TARGET_GOROOT}/bin:${PATH}
                        export GOPATH=/tmp/gotools
                        export GOCACHE="${GOPATH}/cache"

                        mkdir -p "${GOPATH}" /usr/local/etc/vscode-dev-containers "${TARGET_GOPATH}/bin"
                        cd "${GOPATH}"

                        # Use go get for versions of go under 1.16
                        go_install_command=install
                        if [[ "1.16" > "$(go version | grep -oP 'go\K[0-9]+\.[0-9]+(\.[0-9]+)?')" ]]; then
                            export GO111MODULE=on
                            go_install_command=get
                            echo "Go version < 1.16, using go get."
                        fi

                        (echo "${GO_TOOLS}" | xargs -n 1 go ${go_install_command} -v )2>&1 | tee -a /usr/local/etc/vscode-dev-containers/go.log

                        # Move Go tools into path
                        if [ -d "${GOPATH}/bin" ]; then
                            mv "${GOPATH}/bin"/* "${TARGET_GOPATH}/bin/"
                        fi

                        # Install golangci-lint from precompiled binaries
                        if [ "$GOLANGCILINT_VERSION" = "latest" ] || [ "$GOLANGCILINT_VERSION" = "" ]; then
                            echo "Installing golangci-lint latest..."
                            curl -fsSL https://raw.githubusercontent.com/golangci/golangci-lint/master/install.sh | \
                                sh -s -- -b "${TARGET_GOPATH}/bin"
                        else
                            echo "Installing golangci-lint ${GOLANGCILINT_VERSION}..."
                            curl -fsSL https://raw.githubusercontent.com/golangci/golangci-lint/master/install.sh | \
                                sh -s -- -b "${TARGET_GOPATH}/bin" "v${GOLANGCILINT_VERSION}"
                        fi

                        # Remove Go tools temp directory
                        rm -rf "${GOPATH}"
                    fi


                    chown -R "${USERNAME}:golang" "${TARGET_GOROOT}" "${TARGET_GOPATH}"
                    chmod -R g+r+w "${TARGET_GOROOT}" "${TARGET_GOPATH}"
                    find "${TARGET_GOROOT}" -type d -print0 | xargs -n 1 -0 chmod g+s
                    find "${TARGET_GOPATH}" -type d -print0 | xargs -n 1 -0 chmod g+s

                    # Clean up
                    clean_up

                    echo "Done!"
                        "#),
            ])
            .await;
            return Ok(http::Response::builder()
                .status(200)
                .body(AsyncBody::from(response))
                .unwrap());
        }
        if parts.uri.path() == "/v2/devcontainers/features/aws-cli/manifests/1" {
            let response = r#"
                    {
                        "schemaVersion": 2,
                        "mediaType": "application/vnd.oci.image.manifest.v1+json",
                        "config": {
                            "mediaType": "application/vnd.devcontainers",
                            "digest": "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
                            "size": 2
                        },
                        "layers": [
                            {
                                "mediaType": "application/vnd.devcontainers.layer.v1+tar",
                                "digest": "sha256:4e9b04b394fb63e297b3d5f58185406ea45bddb639c2ba83b5a8394643cd5b13",
                                "size": 19968,
                                "annotations": {
                                    "org.opencontainers.image.title": "devcontainer-feature-aws-cli.tgz"
                                }
                            }
                        ],
                        "annotations": {
                            "dev.containers.metadata": "{\"id\":\"aws-cli\",\"version\":\"1.1.3\",\"name\":\"AWS CLI\",\"documentationURL\":\"https://github.com/devcontainers/features/tree/main/src/aws-cli\",\"description\":\"Installs the AWS CLI along with needed dependencies. Useful for base Dockerfiles that often are missing required install dependencies like gpg.\",\"options\":{\"version\":{\"type\":\"string\",\"proposals\":[\"latest\"],\"default\":\"latest\",\"description\":\"Select or enter an AWS CLI version.\"},\"verbose\":{\"type\":\"boolean\",\"default\":true,\"description\":\"Suppress verbose output.\"}},\"customizations\":{\"vscode\":{\"extensions\":[\"AmazonWebServices.aws-toolkit-vscode\"],\"settings\":{\"github.copilot.chat.codeGeneration.instructions\":[{\"text\":\"This dev container includes the AWS CLI along with needed dependencies pre-installed and available on the `PATH`, along with the AWS Toolkit extensions for AWS development.\"}]}}},\"installsAfter\":[\"ghcr.io/devcontainers/features/common-utils\"]}",
                            "com.github.package.type": "devcontainer_feature"
                        }
                    }"#;
            return Ok(http::Response::builder()
                .status(200)
                .body(AsyncBody::from(response))
                .unwrap());
        }
        if parts.uri.path()
            == "/v2/devcontainers/features/aws-cli/blobs/sha256:4e9b04b394fb63e297b3d5f58185406ea45bddb639c2ba83b5a8394643cd5b13"
        {
            let response = build_tarball(vec![
                (
                    "./devcontainer-feature.json",
                    r#"
{
    "id": "aws-cli",
    "version": "1.1.3",
    "name": "AWS CLI",
    "documentationURL": "https://github.com/devcontainers/features/tree/main/src/aws-cli",
    "description": "Installs the AWS CLI along with needed dependencies. Useful for base Dockerfiles that often are missing required install dependencies like gpg.",
    "options": {
        "version": {
            "type": "string",
            "proposals": [
                "latest"
            ],
            "default": "latest",
            "description": "Select or enter an AWS CLI version."
        },
        "verbose": {
            "type": "boolean",
            "default": true,
            "description": "Suppress verbose output."
        }
    },
    "customizations": {
        "vscode": {
            "extensions": [
                "AmazonWebServices.aws-toolkit-vscode"
            ],
            "settings": {
                "github.copilot.chat.codeGeneration.instructions": [
                    {
                        "text": "This dev container includes the AWS CLI along with needed dependencies pre-installed and available on the `PATH`, along with the AWS Toolkit extensions for AWS development."
                    }
                ]
            }
        }
    },
    "installsAfter": [
        "ghcr.io/devcontainers/features/common-utils"
    ]
}
                    "#,
                ),
                (
                    "./install.sh",
                    r#"#!/usr/bin/env bash
                    #-------------------------------------------------------------------------------------------------------------
                    # Copyright (c) Microsoft Corporation. All rights reserved.
                    # Licensed under the MIT License. See https://go.microsoft.com/fwlink/?linkid=2090316 for license information.
                    #-------------------------------------------------------------------------------------------------------------
                    #
                    # Docs: https://github.com/microsoft/vscode-dev-containers/blob/main/script-library/docs/awscli.md
                    # Maintainer: The VS Code and Codespaces Teams

                    set -e

                    # Clean up
                    rm -rf /var/lib/apt/lists/*

                    VERSION=${VERSION:-"latest"}
                    VERBOSE=${VERBOSE:-"true"}

                    AWSCLI_GPG_KEY=FB5DB77FD5C118B80511ADA8A6310ACC4672475C
                    AWSCLI_GPG_KEY_MATERIAL="-----BEGIN PGP PUBLIC KEY BLOCK-----

                    mQINBF2Cr7UBEADJZHcgusOJl7ENSyumXh85z0TRV0xJorM2B/JL0kHOyigQluUG
                    ZMLhENaG0bYatdrKP+3H91lvK050pXwnO/R7fB/FSTouki4ciIx5OuLlnJZIxSzx
                    PqGl0mkxImLNbGWoi6Lto0LYxqHN2iQtzlwTVmq9733zd3XfcXrZ3+LblHAgEt5G
                    TfNxEKJ8soPLyWmwDH6HWCnjZ/aIQRBTIQ05uVeEoYxSh6wOai7ss/KveoSNBbYz
                    gbdzoqI2Y8cgH2nbfgp3DSasaLZEdCSsIsK1u05CinE7k2qZ7KgKAUIcT/cR/grk
                    C6VwsnDU0OUCideXcQ8WeHutqvgZH1JgKDbznoIzeQHJD238GEu+eKhRHcz8/jeG
                    94zkcgJOz3KbZGYMiTh277Fvj9zzvZsbMBCedV1BTg3TqgvdX4bdkhf5cH+7NtWO
                    lrFj6UwAsGukBTAOxC0l/dnSmZhJ7Z1KmEWilro/gOrjtOxqRQutlIqG22TaqoPG
                    fYVN+en3Zwbt97kcgZDwqbuykNt64oZWc4XKCa3mprEGC3IbJTBFqglXmZ7l9ywG
                    EEUJYOlb2XrSuPWml39beWdKM8kzr1OjnlOm6+lpTRCBfo0wa9F8YZRhHPAkwKkX
                    XDeOGpWRj4ohOx0d2GWkyV5xyN14p2tQOCdOODmz80yUTgRpPVQUtOEhXQARAQAB
                    tCFBV1MgQ0xJIFRlYW0gPGF3cy1jbGlAYW1hem9uLmNvbT6JAlQEEwEIAD4WIQT7
                    Xbd/1cEYuAURraimMQrMRnJHXAUCXYKvtQIbAwUJB4TOAAULCQgHAgYVCgkICwIE
                    FgIDAQIeAQIXgAAKCRCmMQrMRnJHXJIXEAChLUIkg80uPUkGjE3jejvQSA1aWuAM
                    yzy6fdpdlRUz6M6nmsUhOExjVIvibEJpzK5mhuSZ4lb0vJ2ZUPgCv4zs2nBd7BGJ
                    MxKiWgBReGvTdqZ0SzyYH4PYCJSE732x/Fw9hfnh1dMTXNcrQXzwOmmFNNegG0Ox
                    au+VnpcR5Kz3smiTrIwZbRudo1ijhCYPQ7t5CMp9kjC6bObvy1hSIg2xNbMAN/Do
                    ikebAl36uA6Y/Uczjj3GxZW4ZWeFirMidKbtqvUz2y0UFszobjiBSqZZHCreC34B
                    hw9bFNpuWC/0SrXgohdsc6vK50pDGdV5kM2qo9tMQ/izsAwTh/d/GzZv8H4lV9eO
                    tEis+EpR497PaxKKh9tJf0N6Q1YLRHof5xePZtOIlS3gfvsH5hXA3HJ9yIxb8T0H
                    QYmVr3aIUse20i6meI3fuV36VFupwfrTKaL7VXnsrK2fq5cRvyJLNzXucg0WAjPF
                    RrAGLzY7nP1xeg1a0aeP+pdsqjqlPJom8OCWc1+6DWbg0jsC74WoesAqgBItODMB
                    rsal1y/q+bPzpsnWjzHV8+1/EtZmSc8ZUGSJOPkfC7hObnfkl18h+1QtKTjZme4d
                    H17gsBJr+opwJw/Zio2LMjQBOqlm3K1A4zFTh7wBC7He6KPQea1p2XAMgtvATtNe
                    YLZATHZKTJyiqA==
                    =vYOk
                    -----END PGP PUBLIC KEY BLOCK-----"

                    if [ "$(id -u)" -ne 0 ]; then
                        echo -e 'Script must be run as root. Use sudo, su, or add "USER root" to your Dockerfile before running this script.'
                        exit 1
                    fi

                    apt_get_update()
                    {
                        if [ "$(find /var/lib/apt/lists/* | wc -l)" = "0" ]; then
                            echo "Running apt-get update..."
                            apt-get update -y
                        fi
                    }

                    # Checks if packages are installed and installs them if not
                    check_packages() {
                        if ! dpkg -s "$@" > /dev/null 2>&1; then
                            apt_get_update
                            apt-get -y install --no-install-recommends "$@"
                        fi
                    }

                    export DEBIAN_FRONTEND=noninteractive

                    check_packages curl ca-certificates gpg dirmngr unzip bash-completion less

                    verify_aws_cli_gpg_signature() {
                        local filePath=$1
                        local sigFilePath=$2
                        local awsGpgKeyring=aws-cli-public-key.gpg

                        echo "${AWSCLI_GPG_KEY_MATERIAL}" | gpg --dearmor > "./${awsGpgKeyring}"
                        gpg --batch --quiet --no-default-keyring --keyring "./${awsGpgKeyring}" --verify "${sigFilePath}" "${filePath}"
                        local status=$?

                        rm "./${awsGpgKeyring}"

                        return ${status}
                    }

                    install() {
                        local scriptZipFile=awscli.zip
                        local scriptSigFile=awscli.sig

                        # See Linux install docs at https://docs.aws.amazon.com/cli/latest/userguide/getting-started-install.html
                        if [ "${VERSION}" != "latest" ]; then
                            local versionStr=-${VERSION}
                        fi
                        architecture=$(dpkg --print-architecture)
                        case "${architecture}" in
                            amd64) architectureStr=x86_64 ;;
                            arm64) architectureStr=aarch64 ;;
                            *)
                                echo "AWS CLI does not support machine architecture '$architecture'. Please use an x86-64 or ARM64 machine."
                                exit 1
                        esac
                        local scriptUrl=https://awscli.amazonaws.com/awscli-exe-linux-${architectureStr}${versionStr}.zip
                        curl "${scriptUrl}" -o "${scriptZipFile}"
                        curl "${scriptUrl}.sig" -o "${scriptSigFile}"

                        verify_aws_cli_gpg_signature "$scriptZipFile" "$scriptSigFile"
                        if (( $? > 0 )); then
                            echo "Could not verify GPG signature of AWS CLI install script. Make sure you provided a valid version."
                            exit 1
                        fi

                        if [ "${VERBOSE}" = "false" ]; then
                            unzip -q "${scriptZipFile}"
                        else
                            unzip "${scriptZipFile}"
                        fi

                        ./aws/install

                        # kubectl bash completion
                        mkdir -p /etc/bash_completion.d
                        cp ./scripts/vendor/aws_bash_completer /etc/bash_completion.d/aws

                        # kubectl zsh completion
                        if [ -e "${USERHOME}/.oh-my-zsh" ]; then
                            mkdir -p "${USERHOME}/.oh-my-zsh/completions"
                            cp ./scripts/vendor/aws_zsh_completer.sh "${USERHOME}/.oh-my-zsh/completions/_aws"
                            chown -R "${USERNAME}" "${USERHOME}/.oh-my-zsh"
                        fi

                        rm -rf ./aws
                    }

                    echo "(*) Installing AWS CLI..."

                    install

                    # Clean up
                    rm -rf /var/lib/apt/lists/*

                    echo "Done!""#,
                ),
                ("./scripts/", r#""#),
                (
                    "./scripts/fetch-latest-completer-scripts.sh",
                    r#"
                        #!/bin/bash
                        #-------------------------------------------------------------------------------------------------------------
                        # Copyright (c) Microsoft Corporation. All rights reserved.
                        # Licensed under the MIT License. See https://go.microsoft.com/fwlink/?linkid=2090316 for license information.
                        #-------------------------------------------------------------------------------------------------------------
                        #
                        # Docs: https://github.com/devcontainers/features/tree/main/src/aws-cli
                        # Maintainer: The Dev Container spec maintainers
                        #
                        # Run this script to replace aws_bash_completer and aws_zsh_completer.sh with the latest and greatest available version
                        #
                        COMPLETER_SCRIPTS=$(dirname "${BASH_SOURCE[0]}")
                        BASH_COMPLETER_SCRIPT="$COMPLETER_SCRIPTS/vendor/aws_bash_completer"
                        ZSH_COMPLETER_SCRIPT="$COMPLETER_SCRIPTS/vendor/aws_zsh_completer.sh"

                        wget https://raw.githubusercontent.com/aws/aws-cli/v2/bin/aws_bash_completer -O "$BASH_COMPLETER_SCRIPT"
                        chmod +x "$BASH_COMPLETER_SCRIPT"

                        wget https://raw.githubusercontent.com/aws/aws-cli/v2/bin/aws_zsh_completer.sh -O "$ZSH_COMPLETER_SCRIPT"
                        chmod +x "$ZSH_COMPLETER_SCRIPT"
                        "#,
                ),
                ("./scripts/vendor/", r#""#),
                (
                    "./scripts/vendor/aws_bash_completer",
                    r#"
                        # Typically that would be added under one of the following paths:
                        # - /etc/bash_completion.d
                        # - /usr/local/etc/bash_completion.d
                        # - /usr/share/bash-completion/completions

                        complete -C aws_completer aws
                        "#,
                ),
                (
                    "./scripts/vendor/aws_zsh_completer.sh",
                    r#"
                        # Source this file to activate auto completion for zsh using the bash
                        # compatibility helper.  Make sure to run `compinit` before, which should be
                        # given usually.
                        #
                        # % source /path/to/zsh_complete.sh
                        #
                        # Typically that would be called somewhere in your .zshrc.
                        #
                        # Note, the overwrite of _bash_complete() is to export COMP_LINE and COMP_POINT
                        # That is only required for zsh <= edab1d3dbe61da7efe5f1ac0e40444b2ec9b9570
                        #
                        # https://github.com/zsh-users/zsh/commit/edab1d3dbe61da7efe5f1ac0e40444b2ec9b9570
                        #
                        # zsh releases prior to that version do not export the required env variables!

                        autoload -Uz bashcompinit
                        bashcompinit -i

                        _bash_complete() {
                          local ret=1
                          local -a suf matches
                          local -x COMP_POINT COMP_CWORD
                          local -a COMP_WORDS COMPREPLY BASH_VERSINFO
                          local -x COMP_LINE="$words"
                          local -A savejobstates savejobtexts

                          (( COMP_POINT = 1 + ${#${(j. .)words[1,CURRENT]}} + $#QIPREFIX + $#IPREFIX + $#PREFIX ))
                          (( COMP_CWORD = CURRENT - 1))
                          COMP_WORDS=( $words )
                          BASH_VERSINFO=( 2 05b 0 1 release )

                          savejobstates=( ${(kv)jobstates} )
                          savejobtexts=( ${(kv)jobtexts} )

                          [[ ${argv[${argv[(I)nospace]:-0}-1]} = -o ]] && suf=( -S '' )

                          matches=( ${(f)"$(compgen $@ -- ${words[CURRENT]})"} )

                          if [[ -n $matches ]]; then
                            if [[ ${argv[${argv[(I)filenames]:-0}-1]} = -o ]]; then
                              compset -P '*/' && matches=( ${matches##*/} )
                              compset -S '/*' && matches=( ${matches%%/*} )
                              compadd -Q -f "${suf[@]}" -a matches && ret=0
                            else
                              compadd -Q "${suf[@]}" -a matches && ret=0
                            fi
                          fi

                          if (( ret )); then
                            if [[ ${argv[${argv[(I)default]:-0}-1]} = -o ]]; then
                              _default "${suf[@]}" && ret=0
                            elif [[ ${argv[${argv[(I)dirnames]:-0}-1]} = -o ]]; then
                              _directories "${suf[@]}" && ret=0
                            fi
                          fi

                          return ret
                        }

                        complete -C aws_completer aws
                        "#,
                ),
            ]).await;

            return Ok(http::Response::builder()
                .status(200)
                .body(AsyncBody::from(response))
                .unwrap());
        }

        Ok(http::Response::builder()
            .status(404)
            .body(http_client::AsyncBody::default())
            .unwrap())
    })
}
