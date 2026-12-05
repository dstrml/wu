use collections::HashMap;
use gpui::{Action, App, DummyKeyboardMapper, KeybindingKeystroke, Keystroke, Unbind};
use serde_json::Value;
use unindent::Unindent;

use crate::{
    KeybindSource, KeymapFile,
    keymap_file::{KeybindUpdateOperation, KeybindUpdateTarget},
};

gpui::actions!(test_keymap_file, [StringAction, InputAction]);

#[test]
fn can_deserialize_keymap_with_trailing_comma() {
    let json = indoc::indoc! {"[
              // Standard macOS bindings
              {
                \"bindings\": {
                  \"up\": \"menu::SelectPrevious\",
                },
              },
            ]
                  "
    };
    KeymapFile::parse(json).unwrap();
}

#[gpui::test]
fn keymap_section_unbinds_are_loaded_before_bindings(cx: &mut App) {
    let key_bindings = match KeymapFile::load(
        indoc::indoc! {r#"
                [
                    {
                        "unbind": {
                            "ctrl-a": "test_keymap_file::StringAction",
                            "ctrl-b": ["test_keymap_file::InputAction", {}]
                        },
                        "bindings": {
                            "ctrl-c": "test_keymap_file::StringAction"
                        }
                    }
                ]
            "#},
        cx,
    ) {
        crate::keymap_file::KeymapFileLoadResult::Success { key_bindings } => key_bindings,
        crate::keymap_file::KeymapFileLoadResult::SomeFailedToLoad { error_message, .. } => {
            panic!("{error_message}");
        }
        crate::keymap_file::KeymapFileLoadResult::JsonParseFailure { error } => {
            panic!("JSON parse error: {error}");
        }
    };

    assert_eq!(key_bindings.len(), 3);
    assert!(
        key_bindings[0]
            .action()
            .partial_eq(&Unbind("test_keymap_file::StringAction".into()))
    );
    assert_eq!(key_bindings[0].action_input(), None);
    assert!(
        key_bindings[1]
            .action()
            .partial_eq(&Unbind("test_keymap_file::InputAction".into()))
    );
    assert_eq!(
        key_bindings[1]
            .action_input()
            .as_ref()
            .map(ToString::to_string),
        Some("{}".to_string())
    );
    assert_eq!(
        key_bindings[2].action().name(),
        "test_keymap_file::StringAction"
    );
}

#[gpui::test]
fn keymap_unbind_loads_valid_target_action_with_input(cx: &mut App) {
    let key_bindings = match KeymapFile::load(
        indoc::indoc! {r#"
                [
                    {
                        "unbind": {
                            "ctrl-a": ["test_keymap_file::InputAction", {}]
                        }
                    }
                ]
            "#},
        cx,
    ) {
        crate::keymap_file::KeymapFileLoadResult::Success { key_bindings } => key_bindings,
        other => panic!("expected Success, got {other:?}"),
    };

    assert_eq!(key_bindings.len(), 1);
    assert!(
        key_bindings[0]
            .action()
            .partial_eq(&Unbind("test_keymap_file::InputAction".into()))
    );
    assert_eq!(
        key_bindings[0]
            .action_input()
            .as_ref()
            .map(ToString::to_string),
        Some("{}".to_string())
    );
}

#[gpui::test]
fn keymap_unbind_rejects_null(cx: &mut App) {
    match KeymapFile::load(
        indoc::indoc! {r#"
                [
                    {
                        "unbind": {
                            "ctrl-a": null
                        }
                    }
                ]
            "#},
        cx,
    ) {
        crate::keymap_file::KeymapFileLoadResult::SomeFailedToLoad {
            key_bindings,
            error_message,
        } => {
            assert!(key_bindings.is_empty());
            assert!(
                error_message
                    .0
                    .contains("expected action name string or [name, input] array.")
            );
        }
        other => panic!("expected SomeFailedToLoad, got {other:?}"),
    }
}

#[gpui::test]
fn keymap_unbind_rejects_unbind_action(cx: &mut App) {
    match KeymapFile::load(
        indoc::indoc! {r#"
                [
                    {
                        "unbind": {
                            "ctrl-a": ["wu::Unbind", "test_keymap_file::StringAction"]
                        }
                    }
                ]
            "#},
        cx,
    ) {
        crate::keymap_file::KeymapFileLoadResult::SomeFailedToLoad {
            key_bindings,
            error_message,
        } => {
            assert!(key_bindings.is_empty());
            assert!(
                error_message
                    .0
                    .contains("can't use `\"wu::Unbind\"` as an unbind target.")
            );
        }
        other => panic!("expected SomeFailedToLoad, got {other:?}"),
    }
}

#[test]
fn keymap_schema_for_unbind_excludes_null_and_unbind_action() {
    fn schema_allows(schema: &Value, expected: &Value) -> bool {
        match schema {
            Value::Object(object) => {
                if object.get("const") == Some(expected) {
                    return true;
                }
                if object.get("type") == Some(&Value::String("null".to_string()))
                    && expected == &Value::Null
                {
                    return true;
                }
                object.values().any(|value| schema_allows(value, expected))
            }
            Value::Array(items) => items.iter().any(|value| schema_allows(value, expected)),
            _ => false,
        }
    }

    let schema = KeymapFile::generate_json_schema_from_inventory();
    let unbind_schema = schema
        .pointer("/$defs/UnbindTargetAction")
        .expect("missing UnbindTargetAction schema");

    assert!(!schema_allows(unbind_schema, &Value::Null));
    assert!(!schema_allows(
        unbind_schema,
        &Value::String(Unbind::name_for_type().to_string())
    ));
    assert!(schema_allows(
        unbind_schema,
        &Value::String("test_keymap_file::StringAction".to_string())
    ));
    assert!(schema_allows(
        unbind_schema,
        &Value::String("test_keymap_file::InputAction".to_string())
    ));
}

#[track_caller]
fn check_keymap_update(
    input: impl ToString,
    operation: KeybindUpdateOperation,
    expected: impl ToString,
) {
    check_keymap_update_with_deprecated_aliases(input, operation, expected, &[]);
}

#[track_caller]
fn check_keymap_update_with_deprecated_aliases(
    input: impl ToString,
    operation: KeybindUpdateOperation,
    expected: impl ToString,
    deprecated_aliases: &[(&'static str, &'static str)],
) {
    let deprecated_aliases = HashMap::from_iter(deprecated_aliases.iter().copied());
    let result = KeymapFile::update_keybinding(
        operation,
        input.to_string(),
        4,
        &gpui::DummyKeyboardMapper,
        &deprecated_aliases,
    )
    .expect("Update succeeded");
    pretty_assertions::assert_eq!(expected.to_string(), result);
}

#[track_caller]
fn parse_keystrokes(keystrokes: &str) -> Vec<KeybindingKeystroke> {
    keystrokes
        .split(' ')
        .map(|s| {
            KeybindingKeystroke::new_with_mapper(
                Keystroke::parse(s).expect("Keystrokes valid"),
                false,
                &DummyKeyboardMapper,
            )
        })
        .collect()
}

#[test]
fn keymap_update() {
    zlog::init_test();

    check_keymap_update(
        "[]",
        KeybindUpdateOperation::add(KeybindUpdateTarget {
            keystrokes: &parse_keystrokes("ctrl-a"),
            action_name: "wu::SomeAction",
            context: None,
            action_arguments: None,
        }),
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        "[]",
        KeybindUpdateOperation::add(KeybindUpdateTarget {
            keystrokes: &parse_keystrokes("\\ a"),
            action_name: "wu::SomeAction",
            context: None,
            action_arguments: None,
        }),
        r#"[
                {
                    "bindings": {
                        "\\ a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        "[]",
        KeybindUpdateOperation::add(KeybindUpdateTarget {
            keystrokes: &parse_keystrokes("ctrl-a"),
            action_name: "wu::SomeAction",
            context: None,
            action_arguments: Some(""),
        }),
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::add(KeybindUpdateTarget {
            keystrokes: &parse_keystrokes("ctrl-b"),
            action_name: "wu::SomeOtherAction",
            context: None,
            action_arguments: None,
        }),
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "bindings": {
                        "ctrl-b": "wu::SomeOtherAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::add(KeybindUpdateTarget {
            keystrokes: &parse_keystrokes("ctrl-b"),
            action_name: "wu::SomeOtherAction",
            context: None,
            action_arguments: Some(r#"{"foo": "bar"}"#),
        }),
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "bindings": {
                        "ctrl-b": [
                            "wu::SomeOtherAction",
                            {
                                "foo": "bar"
                            }
                        ]
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::add(KeybindUpdateTarget {
            keystrokes: &parse_keystrokes("ctrl-b"),
            action_name: "wu::SomeOtherAction",
            context: Some("Zed > Editor && some_condition = true"),
            action_arguments: Some(r#"{"foo": "bar"}"#),
        }),
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "context": "Zed > Editor && some_condition = true",
                    "bindings": {
                        "ctrl-b": [
                            "wu::SomeOtherAction",
                            {
                                "foo": "bar"
                            }
                        ]
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-b"),
                action_name: "wu::SomeOtherAction",
                context: None,
                action_arguments: Some(r#"{"foo": "bar"}"#),
            },
            target_keybind_source: KeybindSource::Base,
        },
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "bindings": {
                        "ctrl-b": [
                            "wu::SomeOtherAction",
                            {
                                "foo": "bar"
                            }
                        ]
                    }
                },
                {
                    "unbind": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
    );

    // Replacing a non-user binding without changing the keystroke should
    // not produce an unbind suppression entry.
    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-a"),
                action_name: "wu::SomeOtherAction",
                context: None,
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::Base,
        },
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeOtherAction"
                    }
                }
            ]"#
        .unindent(),
    );

    // Replacing a non-user binding with a context and a keystroke change
    // should produce a suppression entry that preserves the context.
    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-a"),
                action_name: "wu::SomeAction",
                context: Some("SomeContext"),
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-b"),
                action_name: "wu::SomeOtherAction",
                context: Some("SomeContext"),
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::Default,
        },
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "context": "SomeContext",
                    "bindings": {
                        "ctrl-b": "wu::SomeOtherAction"
                    }
                },
                {
                    "context": "SomeContext",
                    "unbind": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-b"),
                action_name: "wu::SomeOtherAction",
                context: None,
                action_arguments: Some(r#"{"foo": "bar"}"#),
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "bindings": {
                        "ctrl-b": [
                            "wu::SomeOtherAction",
                            {
                                "foo": "bar"
                            }
                        ]
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "\\ a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("\\ a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("\\ b"),
                action_name: "wu::SomeOtherAction",
                context: None,
                action_arguments: Some(r#"{"foo": "bar"}"#),
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "bindings": {
                        "\\ b": [
                            "wu::SomeOtherAction",
                            {
                                "foo": "bar"
                            }
                        ]
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "\\ a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("\\ a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("\\ a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "bindings": {
                        "\\ a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-a"),
                action_name: "wu::SomeNonexistentAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-b"),
                action_name: "wu::SomeOtherAction",
                context: None,
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "bindings": {
                        "ctrl-a": "wu::SomeAction"
                    }
                },
                {
                    "bindings": {
                        "ctrl-b": "wu::SomeOtherAction"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "bindings": {
                        // some comment
                        "ctrl-a": "wu::SomeAction"
                        // some other comment
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-a"),
                action_name: "wu::SomeAction",
                context: None,
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("ctrl-b"),
                action_name: "wu::SomeOtherAction",
                context: None,
                action_arguments: Some(r#"{"foo": "bar"}"#),
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "bindings": {
                        // some comment
                        "ctrl-b": [
                            "wu::SomeOtherAction",
                            {
                                "foo": "bar"
                            }
                        ]
                        // some other comment
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "a": "foo::bar",
                        "b": "baz::qux",
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::bar",
                context: Some("SomeContext"),
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("c"),
                action_name: "foo::baz",
                context: Some("SomeOtherContext"),
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "b": "baz::qux",
                    }
                },
                {
                    "context": "SomeOtherContext",
                    "bindings": {
                        "c": "foo::baz"
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "a": "foo::bar",
                    }
                }
            ]"#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::bar",
                context: Some("SomeContext"),
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                keystrokes: &parse_keystrokes("c"),
                action_name: "foo::baz",
                context: Some("SomeOtherContext"),
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "context": "SomeOtherContext",
                    "bindings": {
                        "c": "foo::baz",
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "a": "foo::bar",
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: Some("SomeContext"),
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::bar",
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "\\ a": "foo::bar",
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: Some("SomeContext"),
                keystrokes: &parse_keystrokes("\\ a"),
                action_name: "foo::bar",
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "a": ["foo::bar", true],
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: Some("SomeContext"),
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::bar",
                action_arguments: Some("true"),
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "b": "foo::baz",
                    }
                },
                {
                    "context": "SomeContext",
                    "bindings": {
                        "a": ["foo::bar", true],
                    }
                },
                {
                    "context": "SomeContext",
                    "bindings": {
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: Some("SomeContext"),
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::bar",
                action_arguments: Some("true"),
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"[
                {
                    "context": "SomeContext",
                    "bindings": {
                        "b": "foo::baz",
                    }
                },
                {
                    "context": "SomeContext",
                    "bindings": {
                        "c": "foo::baz",
                    }
                },
            ]"#
        .unindent(),
    );
    check_keymap_update(
        r#"[
                {
                    "context": "SomeOtherContext",
                    "use_key_equivalents": true,
                    "bindings": {
                        "b": "foo::bar",
                    }
                },
            ]"#
        .unindent(),
        KeybindUpdateOperation::Add {
            source: KeybindUpdateTarget {
                context: Some("SomeContext"),
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::baz",
                action_arguments: Some("true"),
            },
            from: Some(KeybindUpdateTarget {
                context: Some("SomeOtherContext"),
                keystrokes: &parse_keystrokes("b"),
                action_name: "foo::bar",
                action_arguments: None,
            }),
        },
        r#"[
                {
                    "context": "SomeOtherContext",
                    "use_key_equivalents": true,
                    "bindings": {
                        "b": "foo::bar",
                    }
                },
                {
                    "context": "SomeContext",
                    "use_key_equivalents": true,
                    "bindings": {
                        "a": [
                            "foo::baz",
                            true
                        ]
                    }
                }
            ]"#
        .unindent(),
    );

    check_keymap_update(
        r#"[
                {
                    "context": "SomeOtherContext",
                    "use_key_equivalents": true,
                    "bindings": {
                        "b": "foo::bar",
                    }
                },
            ]"#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: Some("SomeContext"),
                keystrokes: &parse_keystrokes("a"),
                action_name: "foo::baz",
                action_arguments: Some("true"),
            },
            target_keybind_source: KeybindSource::Default,
        },
        r#"[
                {
                    "context": "SomeOtherContext",
                    "use_key_equivalents": true,
                    "bindings": {
                        "b": "foo::bar",
                    }
                },
                {
                    "context": "SomeContext",
                    "unbind": {
                        "a": [
                            "foo::baz",
                            true
                        ]
                    }
                }
            ]"#
        .unindent(),
    );
}

#[test]
fn test_keymap_remove_duplicate_binding() {
    zlog::init_test();

    // Repro: user created two identical bindings via the keymap editor UI,
    // resulting in two sections with the same keystrokes and action.
    // Deleting one of them should remove exactly one section.
    check_keymap_update(
        r#"
            [
              {
                "bindings": {
                  "alt-cmd-shift-c": "workspace::CopyRelativePath"
                }
              },
              {
                "bindings": {
                  "alt-cmd-shift-c": "workspace::CopyRelativePath"
                }
              }
            ]
            "#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: None,
                keystrokes: &parse_keystrokes("alt-cmd-shift-c"),
                action_name: "workspace::CopyRelativePath",
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"
            [
              {
                "bindings": {
                  "alt-cmd-shift-c": "workspace::CopyRelativePath"
                }
              }
            ]
            "#
        .unindent(),
    );
}

#[test]
fn test_keymap_update_deprecated_alias_binding() {
    zlog::init_test();

    // The keymap file entry uses a deprecated alias of the action, while the
    // update target uses the canonical name (as reported by the loaded binding).
    let deprecated_aliases = &[("editor::CopyRelativePath", "workspace::CopyRelativePath")];

    check_keymap_update_with_deprecated_aliases(
        r#"
            [
              {
                "bindings": {
                  "alt-cmd-shift-c": "editor::CopyRelativePath",
                  "a": "foo::Bar"
                }
              }
            ]
            "#
        .unindent(),
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: None,
                keystrokes: &parse_keystrokes("alt-cmd-shift-c"),
                action_name: "workspace::CopyRelativePath",
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"
            [
              {
                "bindings": {
                  "a": "foo::Bar"
                }
              }
            ]
            "#
        .unindent(),
        deprecated_aliases,
    );

    // Editing an alias entry should update it in place (rewriting it with the
    // canonical name) instead of falling back to appending a new binding.
    check_keymap_update_with_deprecated_aliases(
        r#"
            [
              {
                "bindings": {
                  "alt-cmd-shift-c": "editor::CopyRelativePath"
                }
              }
            ]
            "#
        .unindent(),
        KeybindUpdateOperation::Replace {
            target: KeybindUpdateTarget {
                context: None,
                keystrokes: &parse_keystrokes("alt-cmd-shift-c"),
                action_name: "workspace::CopyRelativePath",
                action_arguments: None,
            },
            source: KeybindUpdateTarget {
                context: None,
                keystrokes: &parse_keystrokes("ctrl-alt-c"),
                action_name: "workspace::CopyRelativePath",
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"
            [
              {
                "bindings": {
                  "ctrl-alt-c": "workspace::CopyRelativePath"
                }
              }
            ]
            "#
        .unindent(),
        deprecated_aliases,
    );
}

#[test]
fn test_keymap_remove() {
    zlog::init_test();

    check_keymap_update(
        r#"
            [
              {
                "context": "Editor",
                "bindings": {
                  "cmd-k cmd-u": "editor::ConvertToUpperCase",
                  "cmd-k cmd-l": "editor::ConvertToLowerCase",
                  "cmd-[": "pane::GoBack",
                }
              },
            ]
            "#,
        KeybindUpdateOperation::Remove {
            target: KeybindUpdateTarget {
                context: Some("Editor"),
                keystrokes: &parse_keystrokes("cmd-k cmd-l"),
                action_name: "editor::ConvertToLowerCase",
                action_arguments: None,
            },
            target_keybind_source: KeybindSource::User,
        },
        r#"
            [
              {
                "context": "Editor",
                "bindings": {
                  "cmd-k cmd-u": "editor::ConvertToUpperCase",
                  "cmd-[": "pane::GoBack",
                }
              },
            ]
            "#,
    );
}
