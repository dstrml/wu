use std::collections::HashMap;

use crate::{
    devcontainer_api::DevContainerError,
    devcontainer_json::{
        ContainerBuild, DevContainer, DevContainerBuildType, FeatureOptions, ForwardPort,
        HostRequirements, LifecycleCommand, LifecycleScript, MountDefinition, OnAutoForward,
        PortAttributeProtocol, PortAttributes, ShutdownAction, UserEnvProbe, ZedCustomization,
        ZedCustomizationsWrapper, deserialize_devcontainer_json,
    },
};

#[test]
fn override_command_defaults_depend_on_build_type() {
    let image = deserialize_devcontainer_json(r#"{"image":"ubuntu"}"#).expect("image config");
    assert!(image.override_command());

    let dockerfile = deserialize_devcontainer_json(r#"{"build":{"dockerfile":"Dockerfile"}}"#)
        .expect("Dockerfile config");
    assert!(dockerfile.override_command());

    let compose =
        deserialize_devcontainer_json(r#"{"dockerComposeFile":"compose.yaml","service":"app"}"#)
            .expect("Compose config");
    assert!(!compose.override_command());
}

#[test]
fn explicit_override_command_takes_precedence_over_build_type_default() {
    let image = deserialize_devcontainer_json(r#"{"image":"ubuntu","overrideCommand":false}"#)
        .expect("image config");
    assert!(!image.override_command());

    let compose = deserialize_devcontainer_json(
        r#"{
                "dockerComposeFile":"compose.yaml",
                "service":"app",
                "overrideCommand":true
            }"#,
    )
    .expect("Compose config");
    assert!(compose.override_command());
}

#[test]
fn should_deserialize_customizations_with_unknown_keys() {
    let json_with_other_customizations = r#"
            {
                "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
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

    let result = deserialize_devcontainer_json(json_with_other_customizations);

    assert!(
        result.is_ok(),
        "Should ignore unknown customization keys, but got: {:?}",
        result.err()
    );
    let devcontainer = result.expect("ok");
    assert_eq!(
        devcontainer.customizations,
        Some(ZedCustomizationsWrapper {
            zed: ZedCustomization {
                extensions: vec!["vue".to_string(), "ruby".to_string()]
            }
        })
    );
}

#[test]
fn should_deserialize_customizations_without_zed_key() {
    let json_without_zed = r#"
            {
                "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
                "customizations": {
                    "vscode": {
                        "extensions": ["dbaeumer.vscode-eslint"]
                    }
                }
            }
        "#;

    let result = deserialize_devcontainer_json(json_without_zed);

    assert!(
        result.is_ok(),
        "Should handle missing zed key in customizations, but got: {:?}",
        result.err()
    );
    let devcontainer = result.expect("ok");
    assert_eq!(
        devcontainer.customizations,
        Some(ZedCustomizationsWrapper {
            zed: ZedCustomization { extensions: vec![] }
        })
    );
}

#[test]
fn should_deserialize_simple_devcontainer_json() {
    let given_bad_json = "{ \"image\": 123 }";

    let result = deserialize_devcontainer_json(given_bad_json);

    assert!(result.is_err());
    assert_eq!(
        result.expect_err("err"),
        DevContainerError::DevContainerParseFailed
    );

    let given_image_container_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "image": "mcr.microsoft.com/devcontainers/base:ubuntu",
                "name": "myDevContainer",
                "remoteUser": "root",
                "forwardPorts": [
                    "db:5432",
                    3000
                ],
                "portsAttributes": {
                    "3000": {
                        "label": "This Port",
                        "onAutoForward": "notify",
                        "elevateIfNeeded": false,
                        "requireLocalPort": true,
                        "protocol": "https"
                    },
                    "db:5432": {
                        "label": "This Port too",
                        "onAutoForward": "silent",
                        "elevateIfNeeded": true,
                        "requireLocalPort": false,
                        "protocol": "http"
                    }
                },
                "otherPortsAttributes": {
                    "label": "Other Ports",
                    "onAutoForward": "openBrowser",
                    "elevateIfNeeded": true,
                    "requireLocalPort": true,
                    "protocol": "https"
                },
                "updateRemoteUserUID": true,
                "remoteEnv": {
                    "MYVAR1": "myvarvalue",
                    "MYVAR2": "myvarothervalue"
                },
                "initializeCommand": ["echo", "initialize_command"],
                "onCreateCommand": "echo on_create_command",
                "updateContentCommand": {
                    "first": "echo update_content_command",
                    "second": ["echo", "update_content_command"]
                },
                "postCreateCommand": ["echo", "post_create_command"],
                "postStartCommand": "echo post_start_command",
                "postAttachCommand": {
                    "something": "echo post_attach_command",
                    "something1": "echo something else",
                },
                "waitFor": "postStartCommand",
                "userEnvProbe": "loginShell",
                "features": {
              		"ghcr.io/devcontainers/features/aws-cli:1": {},
               "ghcr.io/devcontainers/features/anaconda:1": {}
               	},
                "overrideFeatureInstallOrder": [
                    "ghcr.io/devcontainers/features/anaconda:1",
                    "ghcr.io/devcontainers/features/aws-cli:1"
                ],
                "hostRequirements": {
                    "cpus": 2,
                    "memory": "8gb",
                    "storage": "32gb",
                    // Note that we're not parsing this currently
                    "gpu": true,
                },
                "appPort": 8081,
                "containerEnv": {
                    "MYVAR3": "myvar3",
                    "MYVAR4": "myvar4"
                },
                "containerUser": "myUser",
                "mounts": [
                    {
                        "source": "/localfolder/app",
                        "target": "/workspaces/app",
                        "type": "volume"
                    }
                ],
                "runArgs": [
                    "-c",
                    "some_command"
                ],
                "shutdownAction": "stopContainer",
                "overrideCommand": true,
                "workspaceFolder": "/workspaces",
                "workspaceMount": "source=/app,target=/workspaces/app,type=bind,consistency=cached",
                "customizations": {
                    "vscode": {
                        // Just confirm that this can be included and ignored
                    },
                    "zed": {
                        "extensions": [
                            "html"
                        ]
                    }
                }
            }
            "#;

    let result = deserialize_devcontainer_json(given_image_container_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");
    assert_eq!(
        devcontainer,
        DevContainer {
            image: Some(String::from("mcr.microsoft.com/devcontainers/base:ubuntu")),
            name: Some(String::from("myDevContainer")),
            remote_user: Some(String::from("root")),
            forward_ports: Some(vec![
                ForwardPort::String("db:5432".to_string()),
                ForwardPort::Number(3000),
            ]),
            ports_attributes: Some(HashMap::from([
                (
                    "3000".to_string(),
                    PortAttributes {
                        label: Some("This Port".to_string()),
                        on_auto_forward: OnAutoForward::Notify,
                        elevate_if_needed: false,
                        require_local_port: true,
                        protocol: Some(PortAttributeProtocol::Https)
                    }
                ),
                (
                    "db:5432".to_string(),
                    PortAttributes {
                        label: Some("This Port too".to_string()),
                        on_auto_forward: OnAutoForward::Silent,
                        elevate_if_needed: true,
                        require_local_port: false,
                        protocol: Some(PortAttributeProtocol::Http)
                    }
                )
            ])),
            other_ports_attributes: Some(PortAttributes {
                label: Some("Other Ports".to_string()),
                on_auto_forward: OnAutoForward::OpenBrowser,
                elevate_if_needed: true,
                require_local_port: true,
                protocol: Some(PortAttributeProtocol::Https)
            }),
            update_remote_user_uid: Some(true),
            remote_env: Some(HashMap::from([
                ("MYVAR1".to_string(), "myvarvalue".to_string()),
                ("MYVAR2".to_string(), "myvarothervalue".to_string())
            ])),
            initialize_command: Some(LifecycleScript::from_args(vec![
                "echo".to_string(),
                "initialize_command".to_string()
            ])),
            // String-form lifecycle commands run in /bin/sh -c per the dev container spec.
            on_create_command: Some(LifecycleScript::from_str("echo on_create_command")),
            update_content_command: Some(LifecycleScript::from_map(HashMap::from([
                (
                    "first".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo update_content_command".to_string()
                    ]
                ),
                (
                    "second".to_string(),
                    vec!["echo".to_string(), "update_content_command".to_string()]
                )
            ]))),
            post_create_command: Some(LifecycleScript::from_args(vec![
                "echo".to_string(),
                "post_create_command".to_string()
            ])),
            post_start_command: Some(LifecycleScript::from_str("echo post_start_command")),
            post_attach_command: Some(LifecycleScript::from_map(HashMap::from([
                (
                    "something".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo post_attach_command".to_string()
                    ]
                ),
                (
                    "something1".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo something else".to_string()
                    ]
                )
            ]))),
            wait_for: Some(LifecycleCommand::PostStartCommand),
            user_env_probe: Some(UserEnvProbe::LoginShell),
            features: Some(HashMap::from([
                (
                    "ghcr.io/devcontainers/features/aws-cli:1".to_string(),
                    FeatureOptions::Options(HashMap::new())
                ),
                (
                    "ghcr.io/devcontainers/features/anaconda:1".to_string(),
                    FeatureOptions::Options(HashMap::new())
                )
            ])),
            override_feature_install_order: Some(vec![
                "ghcr.io/devcontainers/features/anaconda:1".to_string(),
                "ghcr.io/devcontainers/features/aws-cli:1".to_string()
            ]),
            host_requirements: Some(HostRequirements {
                cpus: Some(2),
                memory: Some("8gb".to_string()),
                storage: Some("32gb".to_string()),
            }),
            app_port: vec!["8081:8081".to_string()],
            container_env: Some(HashMap::from([
                ("MYVAR3".to_string(), "myvar3".to_string()),
                ("MYVAR4".to_string(), "myvar4".to_string())
            ])),
            container_user: Some("myUser".to_string()),
            mounts: Some(vec![MountDefinition {
                source: Some("/localfolder/app".to_string()),
                target: "/workspaces/app".to_string(),
                mount_type: Some("volume".to_string()),
                ..Default::default()
            }]),
            run_args: Some(vec!["-c".to_string(), "some_command".to_string()]),
            shutdown_action: Some(ShutdownAction::StopContainer),
            override_command: Some(true),
            workspace_folder: Some("/workspaces".to_string()),
            workspace_mount: Some(MountDefinition {
                source: Some("/app".to_string()),
                target: "/workspaces/app".to_string(),
                mount_type: Some("bind".to_string()),
                options: vec!["consistency=cached".to_string()],
                ..Default::default()
            }),
            customizations: Some(ZedCustomizationsWrapper {
                zed: ZedCustomization {
                    extensions: vec!["html".to_string()]
                }
            }),
            ..Default::default()
        }
    );

    assert_eq!(
        devcontainer.build_type(),
        DevContainerBuildType::Image(String::from("mcr.microsoft.com/devcontainers/base:ubuntu"))
    );
}

#[test]
fn should_deserialize_docker_compose_devcontainer_json() {
    let given_docker_compose_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "name": "myDevContainer",
                "remoteUser": "root",
                "forwardPorts": [
                    "db:5432",
                    3000
                ],
                "portsAttributes": {
                    "3000": {
                        "label": "This Port",
                        "onAutoForward": "notify",
                        "elevateIfNeeded": false,
                        "requireLocalPort": true,
                        "protocol": "https"
                    },
                    "db:5432": {
                        "label": "This Port too",
                        "onAutoForward": "silent",
                        "elevateIfNeeded": true,
                        "requireLocalPort": false,
                        "protocol": "http"
                    }
                },
                "otherPortsAttributes": {
                    "label": "Other Ports",
                    "onAutoForward": "openBrowser",
                    "elevateIfNeeded": true,
                    "requireLocalPort": true,
                    "protocol": "https"
                },
                "updateRemoteUserUID": true,
                "remoteEnv": {
                    "MYVAR1": "myvarvalue",
                    "MYVAR2": "myvarothervalue"
                },
                "initializeCommand": ["echo", "initialize_command"],
                "onCreateCommand": "echo on_create_command",
                "updateContentCommand": {
                    "first": "echo update_content_command",
                    "second": ["echo", "update_content_command"]
                },
                "postCreateCommand": ["echo", "post_create_command"],
                "postStartCommand": "echo post_start_command",
                "postAttachCommand": {
                    "something": "echo post_attach_command",
                    "something1": "echo something else",
                },
                "waitFor": "postStartCommand",
                "userEnvProbe": "loginShell",
                "features": {
              		"ghcr.io/devcontainers/features/aws-cli:1": {},
              		"ghcr.io/devcontainers/features/anaconda:1": {}
                	},
                "overrideFeatureInstallOrder": [
                    "ghcr.io/devcontainers/features/anaconda:1",
                    "ghcr.io/devcontainers/features/aws-cli:1"
                ],
                "hostRequirements": {
                    "cpus": 2,
                    "memory": "8gb",
                    "storage": "32gb",
                    // Note that we're not parsing this currently
                    "gpu": true,
                },
                "dockerComposeFile": "docker-compose.yml",
                "service": "myService",
                "runServices": [
                    "myService",
                    "mySupportingService"
                ],
                "workspaceFolder": "/workspaces/thing",
                "shutdownAction": "stopCompose",
                "overrideCommand": true
            }
            "#;
    let result = deserialize_devcontainer_json(given_docker_compose_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");
    assert_eq!(
        devcontainer,
        DevContainer {
            name: Some(String::from("myDevContainer")),
            remote_user: Some(String::from("root")),
            forward_ports: Some(vec![
                ForwardPort::String("db:5432".to_string()),
                ForwardPort::Number(3000),
            ]),
            ports_attributes: Some(HashMap::from([
                (
                    "3000".to_string(),
                    PortAttributes {
                        label: Some("This Port".to_string()),
                        on_auto_forward: OnAutoForward::Notify,
                        elevate_if_needed: false,
                        require_local_port: true,
                        protocol: Some(PortAttributeProtocol::Https)
                    }
                ),
                (
                    "db:5432".to_string(),
                    PortAttributes {
                        label: Some("This Port too".to_string()),
                        on_auto_forward: OnAutoForward::Silent,
                        elevate_if_needed: true,
                        require_local_port: false,
                        protocol: Some(PortAttributeProtocol::Http)
                    }
                )
            ])),
            other_ports_attributes: Some(PortAttributes {
                label: Some("Other Ports".to_string()),
                on_auto_forward: OnAutoForward::OpenBrowser,
                elevate_if_needed: true,
                require_local_port: true,
                protocol: Some(PortAttributeProtocol::Https)
            }),
            update_remote_user_uid: Some(true),
            remote_env: Some(HashMap::from([
                ("MYVAR1".to_string(), "myvarvalue".to_string()),
                ("MYVAR2".to_string(), "myvarothervalue".to_string())
            ])),
            initialize_command: Some(LifecycleScript::from_args(vec![
                "echo".to_string(),
                "initialize_command".to_string()
            ])),
            // String-form lifecycle commands run in /bin/sh -c per the dev container spec.
            on_create_command: Some(LifecycleScript::from_str("echo on_create_command")),
            update_content_command: Some(LifecycleScript::from_map(HashMap::from([
                (
                    "first".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo update_content_command".to_string()
                    ]
                ),
                (
                    "second".to_string(),
                    vec!["echo".to_string(), "update_content_command".to_string()]
                )
            ]))),
            post_create_command: Some(LifecycleScript::from_args(vec![
                "echo".to_string(),
                "post_create_command".to_string()
            ])),
            post_start_command: Some(LifecycleScript::from_str("echo post_start_command")),
            post_attach_command: Some(LifecycleScript::from_map(HashMap::from([
                (
                    "something".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo post_attach_command".to_string()
                    ]
                ),
                (
                    "something1".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo something else".to_string()
                    ]
                )
            ]))),
            wait_for: Some(LifecycleCommand::PostStartCommand),
            user_env_probe: Some(UserEnvProbe::LoginShell),
            features: Some(HashMap::from([
                (
                    "ghcr.io/devcontainers/features/aws-cli:1".to_string(),
                    FeatureOptions::Options(HashMap::new())
                ),
                (
                    "ghcr.io/devcontainers/features/anaconda:1".to_string(),
                    FeatureOptions::Options(HashMap::new())
                )
            ])),
            override_feature_install_order: Some(vec![
                "ghcr.io/devcontainers/features/anaconda:1".to_string(),
                "ghcr.io/devcontainers/features/aws-cli:1".to_string()
            ]),
            host_requirements: Some(HostRequirements {
                cpus: Some(2),
                memory: Some("8gb".to_string()),
                storage: Some("32gb".to_string()),
            }),
            docker_compose_file: Some(vec!["docker-compose.yml".to_string()]),
            service: Some("myService".to_string()),
            run_services: Some(vec![
                "myService".to_string(),
                "mySupportingService".to_string(),
            ]),
            workspace_folder: Some("/workspaces/thing".to_string()),
            shutdown_action: Some(ShutdownAction::StopCompose),
            override_command: Some(true),
            ..Default::default()
        }
    );

    assert_eq!(
        devcontainer.build_type(),
        DevContainerBuildType::DockerCompose
    );
}

#[test]
fn should_deserialize_dockerfile_devcontainer_json() {
    let given_dockerfile_container_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "name": "myDevContainer",
                "remoteUser": "root",
                "forwardPorts": [
                    "db:5432",
                    3000
                ],
                "portsAttributes": {
                    "3000": {
                        "label": "This Port",
                        "onAutoForward": "notify",
                        "elevateIfNeeded": false,
                        "requireLocalPort": true,
                        "protocol": "https"
                    },
                    "db:5432": {
                        "label": "This Port too",
                        "onAutoForward": "silent",
                        "elevateIfNeeded": true,
                        "requireLocalPort": false,
                        "protocol": "http"
                    }
                },
                "otherPortsAttributes": {
                    "label": "Other Ports",
                    "onAutoForward": "openBrowser",
                    "elevateIfNeeded": true,
                    "requireLocalPort": true,
                    "protocol": "https"
                },
                "updateRemoteUserUID": true,
                "remoteEnv": {
                    "MYVAR1": "myvarvalue",
                    "MYVAR2": "myvarothervalue"
                },
                "initializeCommand": ["echo", "initialize_command"],
                "onCreateCommand": "echo on_create_command",
                "updateContentCommand": {
                    "first": "echo update_content_command",
                    "second": ["echo", "update_content_command"]
                },
                "postCreateCommand": ["echo", "post_create_command"],
                "postStartCommand": "echo post_start_command",
                "postAttachCommand": {
                    "something": "echo post_attach_command",
                    "something1": "echo something else",
                },
                "waitFor": "postStartCommand",
                "userEnvProbe": "loginShell",
                "features": {
              		"ghcr.io/devcontainers/features/aws-cli:1": {},
              		"ghcr.io/devcontainers/features/anaconda:1": {}
                	},
                "overrideFeatureInstallOrder": [
                    "ghcr.io/devcontainers/features/anaconda:1",
                    "ghcr.io/devcontainers/features/aws-cli:1"
                ],
                "hostRequirements": {
                    "cpus": 2,
                    "memory": "8gb",
                    "storage": "32gb",
                    // Note that we're not parsing this currently
                    "gpu": true,
                },
                "appPort": 8081,
                "containerEnv": {
                    "MYVAR3": "myvar3",
                    "MYVAR4": "myvar4"
                },
                "containerUser": "myUser",
                "mounts": [
                    {
                        "source": "/localfolder/app",
                        "target": "/workspaces/app",
                        "type": "volume"
                    },
                    "source=dev-containers-cli-bashhistory,target=/home/node/commandhistory",
                ],
                "runArgs": [
                    "-c",
                    "some_command"
                ],
                "shutdownAction": "stopContainer",
                "overrideCommand": true,
                "workspaceFolder": "/workspaces",
                "workspaceMount": "source=/folder,target=/workspace,type=bind,consistency=cached",
                "build": {
                   	"dockerfile": "DockerFile",
                   	"context": "..",
                   	"args": {
                   	    "MYARG": "MYVALUE"
                   	},
                   	"options": [
                   	    "--some-option",
                   	    "--mount"
                   	],
                   	"target": "development",
                   	"cacheFrom": "some_image"
                }
            }
            "#;

    let result = deserialize_devcontainer_json(given_dockerfile_container_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");
    assert_eq!(
        devcontainer,
        DevContainer {
            name: Some(String::from("myDevContainer")),
            remote_user: Some(String::from("root")),
            forward_ports: Some(vec![
                ForwardPort::String("db:5432".to_string()),
                ForwardPort::Number(3000),
            ]),
            ports_attributes: Some(HashMap::from([
                (
                    "3000".to_string(),
                    PortAttributes {
                        label: Some("This Port".to_string()),
                        on_auto_forward: OnAutoForward::Notify,
                        elevate_if_needed: false,
                        require_local_port: true,
                        protocol: Some(PortAttributeProtocol::Https)
                    }
                ),
                (
                    "db:5432".to_string(),
                    PortAttributes {
                        label: Some("This Port too".to_string()),
                        on_auto_forward: OnAutoForward::Silent,
                        elevate_if_needed: true,
                        require_local_port: false,
                        protocol: Some(PortAttributeProtocol::Http)
                    }
                )
            ])),
            other_ports_attributes: Some(PortAttributes {
                label: Some("Other Ports".to_string()),
                on_auto_forward: OnAutoForward::OpenBrowser,
                elevate_if_needed: true,
                require_local_port: true,
                protocol: Some(PortAttributeProtocol::Https)
            }),
            update_remote_user_uid: Some(true),
            remote_env: Some(HashMap::from([
                ("MYVAR1".to_string(), "myvarvalue".to_string()),
                ("MYVAR2".to_string(), "myvarothervalue".to_string())
            ])),
            initialize_command: Some(LifecycleScript::from_args(vec![
                "echo".to_string(),
                "initialize_command".to_string()
            ])),
            // String-form lifecycle commands run in /bin/sh -c per the dev container spec.
            on_create_command: Some(LifecycleScript::from_str("echo on_create_command")),
            update_content_command: Some(LifecycleScript::from_map(HashMap::from([
                (
                    "first".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo update_content_command".to_string()
                    ]
                ),
                (
                    "second".to_string(),
                    vec!["echo".to_string(), "update_content_command".to_string()]
                )
            ]))),
            post_create_command: Some(LifecycleScript::from_args(vec![
                "echo".to_string(),
                "post_create_command".to_string()
            ])),
            post_start_command: Some(LifecycleScript::from_str("echo post_start_command")),
            post_attach_command: Some(LifecycleScript::from_map(HashMap::from([
                (
                    "something".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo post_attach_command".to_string()
                    ]
                ),
                (
                    "something1".to_string(),
                    vec![
                        "/bin/sh".to_string(),
                        "-c".to_string(),
                        "echo something else".to_string()
                    ]
                )
            ]))),
            wait_for: Some(LifecycleCommand::PostStartCommand),
            user_env_probe: Some(UserEnvProbe::LoginShell),
            features: Some(HashMap::from([
                (
                    "ghcr.io/devcontainers/features/aws-cli:1".to_string(),
                    FeatureOptions::Options(HashMap::new())
                ),
                (
                    "ghcr.io/devcontainers/features/anaconda:1".to_string(),
                    FeatureOptions::Options(HashMap::new())
                )
            ])),
            override_feature_install_order: Some(vec![
                "ghcr.io/devcontainers/features/anaconda:1".to_string(),
                "ghcr.io/devcontainers/features/aws-cli:1".to_string()
            ]),
            host_requirements: Some(HostRequirements {
                cpus: Some(2),
                memory: Some("8gb".to_string()),
                storage: Some("32gb".to_string()),
            }),
            app_port: vec!["8081:8081".to_string()],
            container_env: Some(HashMap::from([
                ("MYVAR3".to_string(), "myvar3".to_string()),
                ("MYVAR4".to_string(), "myvar4".to_string())
            ])),
            container_user: Some("myUser".to_string()),
            mounts: Some(vec![
                MountDefinition {
                    source: Some("/localfolder/app".to_string()),
                    target: "/workspaces/app".to_string(),
                    mount_type: Some("volume".to_string()),
                    ..Default::default()
                },
                MountDefinition {
                    source: Some("dev-containers-cli-bashhistory".to_string()),
                    target: "/home/node/commandhistory".to_string(),
                    mount_type: None,
                    ..Default::default()
                }
            ]),
            run_args: Some(vec!["-c".to_string(), "some_command".to_string()]),
            shutdown_action: Some(ShutdownAction::StopContainer),
            override_command: Some(true),
            workspace_folder: Some("/workspaces".to_string()),
            workspace_mount: Some(MountDefinition {
                source: Some("/folder".to_string()),
                target: "/workspace".to_string(),
                mount_type: Some("bind".to_string()),
                options: vec!["consistency=cached".to_string()],
                ..Default::default()
            }),
            build: Some(ContainerBuild {
                dockerfile: "DockerFile".to_string(),
                context: Some("..".to_string()),
                args: Some(HashMap::from([(
                    "MYARG".to_string(),
                    "MYVALUE".to_string()
                )])),
                options: Some(vec!["--some-option".to_string(), "--mount".to_string()]),
                target: Some("development".to_string()),
                cache_from: Some(vec!["some_image".to_string()]),
            }),
            ..Default::default()
        }
    );

    assert_eq!(
        devcontainer.build_type(),
        DevContainerBuildType::Dockerfile(ContainerBuild {
            dockerfile: "DockerFile".to_string(),
            context: Some("..".to_string()),
            args: Some(HashMap::from([(
                "MYARG".to_string(),
                "MYVALUE".to_string()
            )])),
            options: Some(vec!["--some-option".to_string(), "--mount".to_string()]),
            target: Some("development".to_string()),
            cache_from: Some(vec!["some_image".to_string()]),
        })
    );
}

#[test]
fn should_deserialize_app_port_array() {
    let given_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "name": "myDevContainer",
                "remoteUser": "root",
                "appPort": [
                    "8081:8083",
                    "9001",
                ],
                "build": {
                   	"dockerfile": "DockerFile",
                }
            }
            "#;

    let result = deserialize_devcontainer_json(given_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");

    assert_eq!(
        devcontainer.app_port,
        vec!["8081:8083".to_string(), "9001:9001".to_string()]
    )
}

#[test]
fn mount_definition_should_use_bind_type_for_unix_absolute_paths() {
    let mount = MountDefinition {
        source: Some("/home/user/project".to_string()),
        target: "/workspaces/project".to_string(),
        mount_type: None,
        ..Default::default()
    };

    let rendered = mount.to_string();

    assert!(
        rendered.starts_with("type=bind,"),
        "Expected mount type 'bind' for Unix absolute path, but got: {rendered}"
    );
}

#[test]
fn mount_definition_should_use_bind_type_for_windows_unc_paths() {
    let mount = MountDefinition {
        source: Some("\\\\server\\share\\project".to_string()),
        target: "/workspaces/project".to_string(),
        mount_type: None,
        ..Default::default()
    };

    let rendered = mount.to_string();

    assert!(
        rendered.starts_with("type=bind,"),
        "Expected mount type 'bind' for Windows UNC path, but got: {rendered}"
    );
}

#[test]
fn mount_definition_should_use_bind_type_for_windows_absolute_paths() {
    let mount = MountDefinition {
        source: Some("C:\\Users\\mrg\\cli".to_string()),
        target: "/workspaces/cli".to_string(),
        mount_type: None,
        ..Default::default()
    };

    let rendered = mount.to_string();

    assert!(
        rendered.starts_with("type=bind,"),
        "Expected mount type 'bind' for Windows absolute path, but got: {rendered}"
    );
}

#[test]
fn mount_definition_should_omit_source_when_none() {
    let mount = MountDefinition {
        source: None,
        target: "/tmp".to_string(),
        mount_type: Some("tmpfs".to_string()),
        ..Default::default()
    };

    let rendered = mount.to_string();

    assert_eq!(rendered, "type=tmpfs,target=/tmp,consistency=cached");
}

#[test]
fn should_keep_readonly_and_other_options_in_string_mounts() {
    let devcontainer = deserialize_devcontainer_json(
        r#"{
                "image": "ubuntu",
                "workspaceMount": "source=/app,target=/workspaces/app,type=bind,readonly",
                "mounts": [
                    "source=/a,target=/a,type=bind,readonly",
                    "source=/b,target=/b,type=bind,ro",
                    "source=/c,target=/c,type=bind,readonly=true",
                    "source=/d,target=/d,type=bind,readonly=false",
                    "source=/e,target=/e,type=bind,consistency=delegated,bind-propagation=rslave"
                ]
            }"#,
    )
    .unwrap();

    assert_eq!(
        devcontainer.workspace_mount.unwrap().to_string(),
        "type=bind,source=/app,target=/workspaces/app,readonly,consistency=cached"
    );
    assert_eq!(
        devcontainer
            .mounts
            .unwrap()
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>(),
        vec![
            "type=bind,source=/a,target=/a,readonly,consistency=cached",
            "type=bind,source=/b,target=/b,readonly,consistency=cached",
            "type=bind,source=/c,target=/c,readonly,consistency=cached",
            "type=bind,source=/d,target=/d,consistency=cached",
            "type=bind,source=/e,target=/e,consistency=delegated,bind-propagation=rslave",
        ]
    );
}

#[test]
fn should_preserve_readonly_with_case_and_csv_quoting() {
    for (options, read_only) in [
        ("READONLY=false,readonly", true),
        ("ro=false,RO", true),
        ("\"readonly\"", true),
        ("\"readonly=false\",readonly", true),
        ("readonly=1", true),
        ("readonly,readonly=0", false),
        ("ro,readonly=f", false),
        ("readonly=F", false),
        ("readonly=False", false),
        ("readonly=FALSE", false),
    ] {
        let value = format!("type=bind,src=/host,dst=/data,{options}");
        let mount = MountDefinition::parse(&value).unwrap();
        assert_eq!(mount.read_only, read_only, "{value}");
        assert_eq!(
            mount.to_string(),
            format!(
                "type=bind,source=/host,target=/data{},consistency=cached",
                if read_only { ",readonly" } else { "" }
            ),
            "{value}"
        );
    }

    let mount = MountDefinition::parse(
        r#"type=bind,"source=/host/with,readonly=false,commas",target=/data,readonly,"consistency=delegated""#,
    )
    .unwrap();
    assert!(mount.read_only);
    assert_eq!(
        mount.source.as_deref(),
        Some("/host/with,readonly=false,commas")
    );
    assert_eq!(
        mount.to_string(),
        r#"type=bind,"source=/host/with,readonly=false,commas",target=/data,readonly,"consistency=delegated""#
    );

    let value = r#"type=bind,"source=C:\with,""quotes""",target=/data,ro"#;
    let mount = MountDefinition::parse(value).unwrap();
    assert_eq!(mount.source.as_deref(), Some("C:\\with,\"quotes\""));
    assert_eq!(
        mount.to_string(),
        r#"type=bind,"source=C:\with,""quotes""",target=/data,readonly,consistency=cached"#
    );
}

#[test]
fn should_report_unbalanced_quote_in_mount_string() {
    let error = MountDefinition::parse(r#"type=bind,source=/a"b,target=/data"#).unwrap_err();
    assert_eq!(
        error.to_string(),
        r#"mount string has an unbalanced quote: type=bind,source=/a"b,target=/data"#
    );

    let error = MountDefinition::parse("type=bind,source=/a").unwrap_err();
    assert_eq!(
        error.to_string(),
        "mount string missing 'target': type=bind,source=/a"
    );
}

#[test]
fn should_deserialize_port_attributes_with_missing_optional_fields() {
    let json = r#"
        {
            "image": "nginx",
            "portsAttributes": {
                "8080": {
                    "label": "app",
                    "onAutoForward": "silent"
                }
            }
        }
        "#;

    let result = deserialize_devcontainer_json(json);
    assert!(
        result.is_ok(),
        "Expected deserialization to succeed with partial portsAttributes, got: {:?}",
        result.err()
    );

    let devcontainer = result.unwrap();
    let port_attrs = devcontainer.ports_attributes.unwrap();
    let attrs = port_attrs.get("8080").unwrap();
    assert_eq!(attrs.elevate_if_needed, false);
    assert_eq!(attrs.require_local_port, false);
}

#[test]
fn should_deserialize_port_attributes_with_all_fields_omitted() {
    let json = r#"
        {
            "image": "nginx",
            "portsAttributes": {
                "3000": {}
            }
        }
        "#;

    let result = deserialize_devcontainer_json(json);
    assert!(
        result.is_ok(),
        "Expected deserialization to succeed with empty portsAttributes, got: {:?}",
        result.err()
    );

    let devcontainer = result.unwrap();
    let port_attrs = devcontainer.ports_attributes.unwrap();
    let attrs = port_attrs.get("3000").unwrap();
    assert_eq!(attrs.on_auto_forward, OnAutoForward::Notify);
    assert_eq!(attrs.elevate_if_needed, false);
    assert_eq!(attrs.require_local_port, false);
}

#[test]
fn should_fail_validation_with_workspace_mount_only() {
    let given_image_container_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "build": {
                    "dockerfile": "Dockerfile",
                },
                "name": "myDevContainer",
                "workspaceMount": "source=/app,target=/workspaces/app,type=bind,consistency=cached",
                "customizations": {
                    "vscode": {
                        // Just confirm that this can be included and ignored
                    },
                    "zed": {
                        "extensions": [
                            "html"
                        ]
                    }
                }
            }
            "#;

    let result = deserialize_devcontainer_json(given_image_container_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");

    assert_eq!(
        devcontainer.validate_devcontainer_contents(),
        Err(DevContainerError::DevContainerValidationFailed(
            "workspaceMount and workspaceFolder must both be defined, or neither defined"
                .to_string()
        ))
    );
}

#[test]
fn should_fail_validation_with_workspace_folder_only() {
    let given_image_container_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "build": {
                    "dockerfile": "Dockerfile",
                },
                "name": "myDevContainer",
                "workspaceFolder": "/workspaces",
                "customizations": {
                    "vscode": {
                        // Just confirm that this can be included and ignored
                    },
                    "zed": {
                        "extensions": [
                            "html"
                        ]
                    }
                }
            }
            "#;

    let result = deserialize_devcontainer_json(given_image_container_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");

    assert_eq!(
        devcontainer.validate_devcontainer_contents(),
        Err(DevContainerError::DevContainerValidationFailed(
            "workspaceMount and workspaceFolder must both be defined, or neither defined"
                .to_string()
        ))
    );
}

#[test]
fn should_reject_invalid_environment_names() {
    for (json, property) in [
        (
            r#"{"image":"ubuntu","containerEnv":{"":"secret"}}"#,
            "containerEnv",
        ),
        (
            r#"{"image":"ubuntu","containerEnv":{"NAME=VALUE":"secret"}}"#,
            "containerEnv",
        ),
        (
            r#"{"image":"ubuntu","remoteEnv":{"LINE\nBREAK":"secret"}}"#,
            "remoteEnv",
        ),
        (
            r#"{"image":"ubuntu","remoteEnv":{"NAME\u0000NUL":"secret"}}"#,
            "remoteEnv",
        ),
    ] {
        let devcontainer = deserialize_devcontainer_json(json).expect("valid JSON");

        assert_eq!(
            devcontainer.validate_environment_names(),
            Err(DevContainerError::DevContainerValidationFailed(format!(
                "{property} contains an invalid environment variable name"
            )))
        );
    }
}

#[test]
fn should_pass_validation_with_workspace_folder_for_docker_compose() {
    let given_image_container_json = r#"
            // These are some external comments. serde_lenient should handle them
            {
                // These are some internal comments
                "dockerComposeFile": "docker-compose-plain.yml",
                "service": "app",
                "name": "myDevContainer",
                "workspaceFolder": "/workspaces",
                "customizations": {
                    "vscode": {
                        // Just confirm that this can be included and ignored
                    },
                    "zed": {
                        "extensions": [
                            "html"
                        ]
                    }
                }
            }
            "#;

    let result = deserialize_devcontainer_json(given_image_container_json);

    assert!(result.is_ok());
    let devcontainer = result.expect("ok");

    assert!(devcontainer.validate_devcontainer_contents().is_ok());
}

#[test]
fn string_lifecycle_command_runs_in_a_shell() {
    // Per the dev container spec, string-form lifecycle commands MUST run in /bin/sh -c.
    // This regression test guards against #60228, where `from_str("echo $HOME")` was
    // naively split on spaces, exec-ing `["echo", "$HOME"]` directly without a shell,
    // so `$HOME` would not be expanded (the spec mandates shell expansion).
    let json = r#"
        {
            "image": "nginx",
            "postCreateCommand": "echo $HOME"
        }
        "#;

    let result = deserialize_devcontainer_json(json);
    assert!(
        result.is_ok(),
        "Deserialization should succeed: {:?}",
        result.err()
    );

    let dc = result.unwrap();
    if let Some(script) = dc.post_create_command {
        let cmds = script.script_commands();
        let cmd = cmds
            .get("default")
            .expect("String command should have a 'default' key");
        let args: Vec<std::ffi::OsString> = cmd.get_args().map(|a| a.to_os_string()).collect();
        assert_eq!(
            cmd.get_program(),
            std::ffi::OsStr::new("/bin/sh"),
            "String-form lifecycle command program must be /bin/sh"
        );
        assert_eq!(
            args,
            vec![
                std::ffi::OsString::from("-c"),
                std::ffi::OsString::from("echo $HOME"),
            ],
            "String-form lifecycle command args must be -c <script> so the shell expands $HOME"
        );
    } else {
        panic!("Expected post_create_command to be Some");
    }
}

#[test]
fn array_lifecycle_command_runs_directly() {
    // Per the dev container spec, array-form lifecycle commands MUST exec directly
    // without a shell wrapper.
    let json = r#"
        {
            "image": "nginx",
            "postCreateCommand": ["/usr/bin/env", "echo", "hello"]
        }
        "#;

    let result = deserialize_devcontainer_json(json);
    assert!(
        result.is_ok(),
        "Deserialization should succeed: {:?}",
        result.err()
    );

    let dc = result.unwrap();
    if let Some(script) = dc.post_create_command {
        let cmds = script.script_commands();
        let cmd = cmds
            .get("default")
            .expect("Array command should have a 'default' key");
        let args: Vec<std::ffi::OsString> = cmd.get_args().map(|a| a.to_os_string()).collect();
        assert_eq!(
            cmd.get_program(),
            std::ffi::OsStr::new("/usr/bin/env"),
            "Array-form lifecycle command must exec the first element directly"
        );
        assert_eq!(
            args,
            vec![
                std::ffi::OsString::from("echo"),
                std::ffi::OsString::from("hello"),
            ],
            "Array-form lifecycle command must pass remaining elements as args without a shell wrapper"
        );
    } else {
        panic!("Expected post_create_command to be Some");
    }
}
