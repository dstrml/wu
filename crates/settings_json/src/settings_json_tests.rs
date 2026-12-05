use super::*;
use serde_json::{Value, json};
use unindent::Unindent;

#[test]
fn object_replace() {
    #[track_caller]
    fn check_object_replace(
        input: String,
        key_path: &[&str],
        value: Option<Value>,
        expected: String,
    ) {
        let result = replace_value_in_json_text(&input, key_path, 4, value.as_ref(), None);
        let mut result_str = input;
        result_str.replace_range(result.0, &result.1);
        pretty_assertions::assert_eq!(expected, result_str);
    }
    check_object_replace(
        r#"{
                "a": 1,
                "b": 2
            }"#
        .unindent(),
        &["b"],
        Some(json!(3)),
        r#"{
                "a": 1,
                "b": 3
            }"#
        .unindent(),
    );
    check_object_replace(
        r#"{
                "a": 1,
                "b": 2
            }"#
        .unindent(),
        &["b"],
        None,
        r#"{
                "a": 1
            }"#
        .unindent(),
    );
    check_object_replace(
        r#"{
                "a": 1,
                "b": 2
            }"#
        .unindent(),
        &["c"],
        Some(json!(3)),
        r#"{
                "c": 3,
                "a": 1,
                "b": 2
            }"#
        .unindent(),
    );
    check_object_replace(
        r#"{
                "a": 1,
                "b": {
                    "c": 2,
                    "d": 3,
                }
            }"#
        .unindent(),
        &["b", "c"],
        Some(json!([1, 2, 3])),
        r#"{
                "a": 1,
                "b": {
                    "c": [
                        1,
                        2,
                        3
                    ],
                    "d": 3,
                }
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "name": "old_name",
                "id": 123
            }"#
        .unindent(),
        &["name"],
        Some(json!("new_name")),
        r#"{
                "name": "new_name",
                "id": 123
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "enabled": false,
                "count": 5
            }"#
        .unindent(),
        &["enabled"],
        Some(json!(true)),
        r#"{
                "enabled": true,
                "count": 5
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "value": null,
                "other": "test"
            }"#
        .unindent(),
        &["value"],
        Some(json!(42)),
        r#"{
                "value": 42,
                "other": "test"
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "config": {
                    "old": true
                },
                "name": "test"
            }"#
        .unindent(),
        &["config"],
        Some(json!({"new": false, "count": 3})),
        r#"{
                "config": {
                    "new": false,
                    "count": 3
                },
                "name": "test"
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                // This is a comment
                "a": 1,
                "b": 2 // Another comment
            }"#
        .unindent(),
        &["b"],
        Some(json!({"foo": "bar"})),
        r#"{
                // This is a comment
                "a": 1,
                "b": {
                    "foo": "bar"
                } // Another comment
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{}"#.to_string(),
        &["new_key"],
        Some(json!("value")),
        r#"{
                "new_key": "value"
            }
            "#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "only_key": 123
            }"#
        .unindent(),
        &["only_key"],
        None,
        "{\n    \n}".to_string(),
    );

    check_object_replace(
        r#"{
                "level1": {
                    "level2": {
                        "level3": {
                            "target": "old"
                        }
                    }
                }
            }"#
        .unindent(),
        &["level1", "level2", "level3", "target"],
        Some(json!("new")),
        r#"{
                "level1": {
                    "level2": {
                        "level3": {
                            "target": "new"
                        }
                    }
                }
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "parent": {}
            }"#
        .unindent(),
        &["parent", "child"],
        Some(json!("value")),
        r#"{
                "parent": {
                    "child": "value"
                }
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "a": 1,
                "b": 2,
            }"#
        .unindent(),
        &["b"],
        Some(json!(3)),
        r#"{
                "a": 1,
                "b": 3,
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "items": [1, 2, 3],
                "count": 3
            }"#
        .unindent(),
        &["items", "1"],
        Some(json!(5)),
        r#"{
                "items": {
                    "1": 5
                },
                "count": 3
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "items": [1, 2, 3],
                "count": 3
            }"#
        .unindent(),
        &["items", "1"],
        None,
        r#"{
                "items": {
                    "1": null
                },
                "count": 3
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "items": [1, 2, 3],
                "count": 3
            }"#
        .unindent(),
        &["items"],
        Some(json!(["a", "b", "c", "d"])),
        r#"{
                "items": [
                    "a",
                    "b",
                    "c",
                    "d"
                ],
                "count": 3
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                "0": "zero",
                "1": "one"
            }"#
        .unindent(),
        &["1"],
        Some(json!("ONE")),
        r#"{
                "0": "zero",
                "1": "ONE"
            }"#
        .unindent(),
    );
    // Test with comments between object members
    check_object_replace(
        r#"{
                "a": 1,
                // Comment between members
                "b": 2,
                /* Block comment */
                "c": 3
            }"#
        .unindent(),
        &["b"],
        Some(json!({"nested": true})),
        r#"{
                "a": 1,
                // Comment between members
                "b": {
                    "nested": true
                },
                /* Block comment */
                "c": 3
            }"#
        .unindent(),
    );

    // Test with trailing comments on replaced value
    check_object_replace(
        r#"{
                "a": 1, // keep this comment
                "b": 2  // this should stay
            }"#
        .unindent(),
        &["a"],
        Some(json!("changed")),
        r#"{
                "a": "changed", // keep this comment
                "b": 2  // this should stay
            }"#
        .unindent(),
    );

    // Test with deep indentation
    check_object_replace(
        r#"{
                        "deeply": {
                                "nested": {
                                        "value": "old"
                                }
                        }
                }"#
        .unindent(),
        &["deeply", "nested", "value"],
        Some(json!("new")),
        r#"{
                        "deeply": {
                                "nested": {
                                        "value": "new"
                                }
                        }
                }"#
        .unindent(),
    );

    // Test removing value with comment preservation
    check_object_replace(
        r#"{
                // Header comment
                "a": 1,
                // This comment belongs to b
                "b": 2,
                // This comment belongs to c
                "c": 3
            }"#
        .unindent(),
        &["b"],
        None,
        r#"{
                // Header comment
                "a": 1,
                // This comment belongs to b
                // This comment belongs to c
                "c": 3
            }"#
        .unindent(),
    );

    // Test with multiline block comments
    check_object_replace(
        r#"{
                /*
                 * This is a multiline
                 * block comment
                 */
                "value": "old",
                /* Another block */ "other": 123
            }"#
        .unindent(),
        &["value"],
        Some(json!("new")),
        r#"{
                /*
                 * This is a multiline
                 * block comment
                 */
                "value": "new",
                /* Another block */ "other": 123
            }"#
        .unindent(),
    );

    check_object_replace(
        r#"{
                // This object is empty
            }"#
        .unindent(),
        &["key"],
        Some(json!("value")),
        r#"{
                // This object is empty
                "key": "value"
            }
            "#
        .unindent(),
    );

    // Test replacing in object with only comments
    check_object_replace(
        r#"{
                // Comment 1
                // Comment 2
            }"#
        .unindent(),
        &["new"],
        Some(json!(42)),
        r#"{
                // Comment 1
                // Comment 2
                "new": 42
            }
            "#
        .unindent(),
    );

    // Test with inconsistent spacing
    check_object_replace(
        r#"{
              "a":1,
                    "b"  :  2  ,
                "c":   3
            }"#
        .unindent(),
        &["b"],
        Some(json!("spaced")),
        r#"{
              "a":1,
                    "b"  :  "spaced"  ,
                "c":   3
            }"#
        .unindent(),
    );
}

#[test]
fn object_replace_array() {
    // Tests replacing values within arrays that are nested inside objects.
    // Uses "#N" syntax in key paths to indicate array indices.
    #[track_caller]
    fn check_object_replace_array(
        input: String,
        key_path: &[&str],
        value: Option<Value>,
        expected: String,
    ) {
        let result = replace_value_in_json_text(&input, key_path, 4, value.as_ref(), None);
        let mut result_str = input;
        result_str.replace_range(result.0, &result.1);
        pretty_assertions::assert_eq!(expected, result_str);
    }

    // Basic array element replacement
    check_object_replace_array(
        r#"{
                "a": [1, 3],
            }"#
        .unindent(),
        &["a", "#1"],
        Some(json!(2)),
        r#"{
                "a": [1, 2],
            }"#
        .unindent(),
    );

    // Replace first element
    check_object_replace_array(
        r#"{
                "items": [1, 2, 3]
            }"#
        .unindent(),
        &["items", "#0"],
        Some(json!(10)),
        r#"{
                "items": [10, 2, 3]
            }"#
        .unindent(),
    );

    // Replace last element
    check_object_replace_array(
        r#"{
                "items": [1, 2, 3]
            }"#
        .unindent(),
        &["items", "#2"],
        Some(json!(30)),
        r#"{
                "items": [1, 2, 30]
            }"#
        .unindent(),
    );

    // Replace string in array
    check_object_replace_array(
        r#"{
                "names": ["alice", "bob", "charlie"]
            }"#
        .unindent(),
        &["names", "#1"],
        Some(json!("robert")),
        r#"{
                "names": ["alice", "robert", "charlie"]
            }"#
        .unindent(),
    );

    // Replace boolean
    check_object_replace_array(
        r#"{
                "flags": [true, false, true]
            }"#
        .unindent(),
        &["flags", "#0"],
        Some(json!(false)),
        r#"{
                "flags": [false, false, true]
            }"#
        .unindent(),
    );

    // Replace null with value
    check_object_replace_array(
        r#"{
                "values": [null, 2, null]
            }"#
        .unindent(),
        &["values", "#0"],
        Some(json!(1)),
        r#"{
                "values": [1, 2, null]
            }"#
        .unindent(),
    );

    // Replace value with null
    check_object_replace_array(
        r#"{
                "data": [1, 2, 3]
            }"#
        .unindent(),
        &["data", "#1"],
        Some(json!(null)),
        r#"{
                "data": [1, null, 3]
            }"#
        .unindent(),
    );

    // Replace simple value with object
    check_object_replace_array(
        r#"{
                "list": [1, 2, 3]
            }"#
        .unindent(),
        &["list", "#1"],
        Some(json!({"value": 2, "label": "two"})),
        r#"{
                "list": [1, { "value": 2, "label": "two" }, 3]
            }"#
        .unindent(),
    );

    // Replace simple value with nested array
    check_object_replace_array(
        r#"{
                "matrix": [1, 2, 3]
            }"#
        .unindent(),
        &["matrix", "#1"],
        Some(json!([20, 21, 22])),
        r#"{
                "matrix": [1, [ 20, 21, 22 ], 3]
            }"#
        .unindent(),
    );

    // Replace object in array
    check_object_replace_array(
        r#"{
                "users": [
                    {"name": "alice"},
                    {"name": "bob"},
                    {"name": "charlie"}
                ]
            }"#
        .unindent(),
        &["users", "#1"],
        Some(json!({"name": "robert", "age": 30})),
        r#"{
                "users": [
                    {"name": "alice"},
                    { "name": "robert", "age": 30 },
                    {"name": "charlie"}
                ]
            }"#
        .unindent(),
    );

    // Replace property within object in array
    check_object_replace_array(
        r#"{
                "users": [
                    {"name": "alice", "age": 25},
                    {"name": "bob", "age": 30},
                    {"name": "charlie", "age": 35}
                ]
            }"#
        .unindent(),
        &["users", "#1", "age"],
        Some(json!(31)),
        r#"{
                "users": [
                    {"name": "alice", "age": 25},
                    {"name": "bob", "age": 31},
                    {"name": "charlie", "age": 35}
                ]
            }"#
        .unindent(),
    );

    // Add new property to object in array
    check_object_replace_array(
        r#"{
                "items": [
                    {"id": 1},
                    {"id": 2},
                    {"id": 3}
                ]
            }"#
        .unindent(),
        &["items", "#1", "name"],
        Some(json!("Item Two")),
        r#"{
                "items": [
                    {"id": 1},
                    {"name": "Item Two", "id": 2},
                    {"id": 3}
                ]
            }"#
        .unindent(),
    );

    // Remove property from object in array
    check_object_replace_array(
        r#"{
                "items": [
                    {"id": 1, "name": "one"},
                    {"id": 2, "name": "two"},
                    {"id": 3, "name": "three"}
                ]
            }"#
        .unindent(),
        &["items", "#1", "name"],
        None,
        r#"{
                "items": [
                    {"id": 1, "name": "one"},
                    {"id": 2},
                    {"id": 3, "name": "three"}
                ]
            }"#
        .unindent(),
    );

    // Deeply nested: array in object in array
    check_object_replace_array(
        r#"{
                "data": [
                    {
                        "values": [1, 2, 3]
                    },
                    {
                        "values": [4, 5, 6]
                    }
                ]
            }"#
        .unindent(),
        &["data", "#0", "values", "#1"],
        Some(json!(20)),
        r#"{
                "data": [
                    {
                        "values": [1, 20, 3]
                    },
                    {
                        "values": [4, 5, 6]
                    }
                ]
            }"#
        .unindent(),
    );

    // Multiple levels of nesting
    check_object_replace_array(
        r#"{
                "root": {
                    "level1": [
                        {
                            "level2": {
                                "level3": [10, 20, 30]
                            }
                        }
                    ]
                }
            }"#
        .unindent(),
        &["root", "level1", "#0", "level2", "level3", "#2"],
        Some(json!(300)),
        r#"{
                "root": {
                    "level1": [
                        {
                            "level2": {
                                "level3": [10, 20, 300]
                            }
                        }
                    ]
                }
            }"#
        .unindent(),
    );

    // Array with mixed types
    check_object_replace_array(
        r#"{
                "mixed": [1, "two", true, null, {"five": 5}]
            }"#
        .unindent(),
        &["mixed", "#3"],
        Some(json!({"four": 4})),
        r#"{
                "mixed": [1, "two", true, { "four": 4 }, {"five": 5}]
            }"#
        .unindent(),
    );

    // Replace with complex object
    check_object_replace_array(
        r#"{
                "config": [
                    "simple",
                    "values"
                ]
            }"#
        .unindent(),
        &["config", "#0"],
        Some(json!({
            "type": "complex",
            "settings": {
                "enabled": true,
                "level": 5
            }
        })),
        r#"{
                "config": [
                    {
                        "type": "complex",
                        "settings": {
                            "enabled": true,
                            "level": 5
                        }
                    },
                    "values"
                ]
            }"#
        .unindent(),
    );

    // Array with trailing comma
    check_object_replace_array(
        r#"{
                "items": [
                    1,
                    2,
                    3,
                ]
            }"#
        .unindent(),
        &["items", "#1"],
        Some(json!(20)),
        r#"{
                "items": [
                    1,
                    20,
                    3,
                ]
            }"#
        .unindent(),
    );

    // Array with comments
    check_object_replace_array(
        r#"{
                "items": [
                    1, // first item
                    2, // second item
                    3  // third item
                ]
            }"#
        .unindent(),
        &["items", "#1"],
        Some(json!(20)),
        r#"{
                "items": [
                    1, // first item
                    20, // second item
                    3  // third item
                ]
            }"#
        .unindent(),
    );

    // Multiple arrays in object
    check_object_replace_array(
        r#"{
                "first": [1, 2, 3],
                "second": [4, 5, 6],
                "third": [7, 8, 9]
            }"#
        .unindent(),
        &["second", "#1"],
        Some(json!(50)),
        r#"{
                "first": [1, 2, 3],
                "second": [4, 50, 6],
                "third": [7, 8, 9]
            }"#
        .unindent(),
    );

    // Empty array - add first element
    check_object_replace_array(
        r#"{
                "empty": []
            }"#
        .unindent(),
        &["empty", "#0"],
        Some(json!("first")),
        r#"{
                "empty": ["first"]
            }"#
        .unindent(),
    );

    // Array of arrays
    check_object_replace_array(
        r#"{
                "matrix": [
                    [1, 2],
                    [3, 4],
                    [5, 6]
                ]
            }"#
        .unindent(),
        &["matrix", "#1", "#0"],
        Some(json!(30)),
        r#"{
                "matrix": [
                    [1, 2],
                    [30, 4],
                    [5, 6]
                ]
            }"#
        .unindent(),
    );

    // Replace nested object property in array element
    check_object_replace_array(
        r#"{
                "users": [
                    {
                        "name": "alice",
                        "address": {
                            "city": "NYC",
                            "zip": "10001"
                        }
                    }
                ]
            }"#
        .unindent(),
        &["users", "#0", "address", "city"],
        Some(json!("Boston")),
        r#"{
                "users": [
                    {
                        "name": "alice",
                        "address": {
                            "city": "Boston",
                            "zip": "10001"
                        }
                    }
                ]
            }"#
        .unindent(),
    );

    // Add element past end of array
    check_object_replace_array(
        r#"{
                "items": [1, 2]
            }"#
        .unindent(),
        &["items", "#5"],
        Some(json!(6)),
        r#"{
                "items": [1, 2, 6]
            }"#
        .unindent(),
    );

    // Complex nested structure
    check_object_replace_array(
        r#"{
                "app": {
                    "modules": [
                        {
                            "name": "auth",
                            "routes": [
                                {"path": "/login", "method": "POST"},
                                {"path": "/logout", "method": "POST"}
                            ]
                        },
                        {
                            "name": "api",
                            "routes": [
                                {"path": "/users", "method": "GET"},
                                {"path": "/users", "method": "POST"}
                            ]
                        }
                    ]
                }
            }"#
        .unindent(),
        &["app", "modules", "#1", "routes", "#0", "method"],
        Some(json!("PUT")),
        r#"{
                "app": {
                    "modules": [
                        {
                            "name": "auth",
                            "routes": [
                                {"path": "/login", "method": "POST"},
                                {"path": "/logout", "method": "POST"}
                            ]
                        },
                        {
                            "name": "api",
                            "routes": [
                                {"path": "/users", "method": "PUT"},
                                {"path": "/users", "method": "POST"}
                            ]
                        }
                    ]
                }
            }"#
        .unindent(),
    );

    // Escaped strings in array
    check_object_replace_array(
        r#"{
                "messages": ["hello", "world"]
            }"#
        .unindent(),
        &["messages", "#0"],
        Some(json!("hello \"quoted\" world")),
        r#"{
                "messages": ["hello \"quoted\" world", "world"]
            }"#
        .unindent(),
    );

    // Block comments
    check_object_replace_array(
        r#"{
                "data": [
                    /* first */ 1,
                    /* second */ 2,
                    /* third */ 3
                ]
            }"#
        .unindent(),
        &["data", "#1"],
        Some(json!(20)),
        r#"{
                "data": [
                    /* first */ 1,
                    /* second */ 20,
                    /* third */ 3
                ]
            }"#
        .unindent(),
    );

    // Inline array
    check_object_replace_array(
        r#"{"items": [1, 2, 3], "count": 3}"#.to_string(),
        &["items", "#1"],
        Some(json!(20)),
        r#"{"items": [1, 20, 3], "count": 3}"#.to_string(),
    );

    // Single element array
    check_object_replace_array(
        r#"{
                "single": [42]
            }"#
        .unindent(),
        &["single", "#0"],
        Some(json!(100)),
        r#"{
                "single": [100]
            }"#
        .unindent(),
    );

    // Inconsistent formatting
    check_object_replace_array(
        r#"{
                "messy": [1,
                    2,
                        3,
                4]
            }"#
        .unindent(),
        &["messy", "#2"],
        Some(json!(30)),
        r#"{
                "messy": [1,
                    2,
                        30,
                4]
            }"#
        .unindent(),
    );

    // Creates array if has numbered key
    check_object_replace_array(
        r#"{
                "array": {"foo": "bar"}
            }"#
        .unindent(),
        &["array", "#3"],
        Some(json!(4)),
        r#"{
                "array": [
                    4
                ]
            }"#
        .unindent(),
    );

    // Replace non-array element within array with array
    check_object_replace_array(
        r#"{
                "matrix": [
                    [1, 2],
                    [3, 4],
                    [5, 6]
                ]
            }"#
        .unindent(),
        &["matrix", "#1", "#0"],
        Some(json!(["foo", "bar"])),
        r#"{
                "matrix": [
                    [1, 2],
                    [[ "foo", "bar" ], 4],
                    [5, 6]
                ]
            }"#
        .unindent(),
    );
    // Replace non-array element within array with array
    check_object_replace_array(
        r#"{
                "matrix": [
                    [1, 2],
                    [3, 4],
                    [5, 6]
                ]
            }"#
        .unindent(),
        &["matrix", "#1", "#0", "#3"],
        Some(json!(["foo", "bar"])),
        r#"{
                "matrix": [
                    [1, 2],
                    [[ [ "foo", "bar" ] ], 4],
                    [5, 6]
                ]
            }"#
        .unindent(),
    );

    // Create array in key that doesn't exist
    check_object_replace_array(
        r#"{
                "foo": {}
            }"#
        .unindent(),
        &["foo", "bar", "#0"],
        Some(json!({"is_object": true})),
        r#"{
                "foo": {
                    "bar": [
                        {
                            "is_object": true
                        }
                    ]
                }
            }"#
        .unindent(),
    );
}

#[test]
fn array_replace() {
    #[track_caller]
    fn check_array_replace(
        input: impl ToString,
        index: usize,
        key_path: &[&str],
        value: Option<Value>,
        expected: impl ToString,
    ) {
        let input = input.to_string();
        let result = replace_top_level_array_value_in_json_text(
            &input,
            key_path,
            value.as_ref(),
            None,
            index,
            4,
        );
        let mut result_str = input;
        result_str.replace_range(result.0, &result.1);
        pretty_assertions::assert_eq!(expected.to_string(), result_str);
    }

    check_array_replace(r#"[1, 3, 3]"#, 1, &[], Some(json!(2)), r#"[1, 2, 3]"#);
    check_array_replace(r#"[1, 3, 3]"#, 2, &[], Some(json!(2)), r#"[1, 3, 2]"#);
    check_array_replace(r#"[1, 3, 3,]"#, 3, &[], Some(json!(2)), r#"[1, 3, 3, 2]"#);
    check_array_replace(r#"[1, 3, 3,]"#, 100, &[], Some(json!(2)), r#"[1, 3, 3, 2]"#);
    check_array_replace(
        r#"[
                1,
                2,
                3,
            ]"#
        .unindent(),
        1,
        &[],
        Some(json!({"foo": "bar", "baz": "qux"})),
        r#"[
                1,
                {
                    "foo": "bar",
                    "baz": "qux"
                },
                3,
            ]"#
        .unindent(),
    );
    check_array_replace(
        r#"[1, 3, 3,]"#,
        1,
        &[],
        Some(json!({"foo": "bar", "baz": "qux"})),
        r#"[1, { "foo": "bar", "baz": "qux" }, 3,]"#,
    );

    check_array_replace(
        r#"[1, { "foo": "bar", "baz": "qux" }, 3,]"#,
        1,
        &["baz"],
        Some(json!({"qux": "quz"})),
        r#"[1, { "foo": "bar", "baz": { "qux": "quz" } }, 3,]"#,
    );

    check_array_replace(
        r#"[
                1,
                {
                    "foo": "bar",
                    "baz": "qux"
                },
                3
            ]"#,
        1,
        &["baz"],
        Some(json!({"qux": "quz"})),
        r#"[
                1,
                {
                    "foo": "bar",
                    "baz": {
                        "qux": "quz"
                    }
                },
                3
            ]"#,
    );

    check_array_replace(
        r#"[
                1,
                {
                    "foo": "bar",
                    "baz": {
                        "qux": "quz"
                    }
                },
                3
            ]"#,
        1,
        &["baz"],
        Some(json!("qux")),
        r#"[
                1,
                {
                    "foo": "bar",
                    "baz": "qux"
                },
                3
            ]"#,
    );

    check_array_replace(
        r#"[
                1,
                {
                    "foo": "bar",
                    // some comment to keep
                    "baz": {
                        // some comment to remove
                        "qux": "quz"
                    }
                    // some other comment to keep
                },
                3
            ]"#,
        1,
        &["baz"],
        Some(json!("qux")),
        r#"[
                1,
                {
                    "foo": "bar",
                    // some comment to keep
                    "baz": "qux"
                    // some other comment to keep
                },
                3
            ]"#,
    );

    // Test with comments between array elements
    check_array_replace(
        r#"[
                1,
                // This is element 2
                2,
                /* Block comment */ 3,
                4 // Trailing comment
            ]"#,
        2,
        &[],
        Some(json!("replaced")),
        r#"[
                1,
                // This is element 2
                2,
                /* Block comment */ "replaced",
                4 // Trailing comment
            ]"#,
    );

    // Test empty array with comments
    check_array_replace(
        r#"[
                // Empty array with comment
            ]"#
        .unindent(),
        0,
        &[],
        Some(json!("first")),
        r#"[
                // Empty array with comment
                "first"
            ]"#
        .unindent(),
    );
    check_array_replace(
        r#"[]"#.unindent(),
        0,
        &[],
        Some(json!("first")),
        r#"["first"]"#.unindent(),
    );

    // Test array with leading comments
    check_array_replace(
        r#"[
                // Leading comment
                // Another leading comment
                1,
                2
            ]"#,
        0,
        &[],
        Some(json!({"new": "object"})),
        r#"[
                // Leading comment
                // Another leading comment
                {
                    "new": "object"
                },
                2
            ]"#,
    );

    // Test with deep indentation
    check_array_replace(
        r#"[
                        1,
                        2,
                        3
                    ]"#,
        1,
        &[],
        Some(json!("deep")),
        r#"[
                        1,
                        "deep",
                        3
                    ]"#,
    );

    // Test with mixed spacing
    check_array_replace(
        r#"[1,2,   3,    4]"#,
        2,
        &[],
        Some(json!("spaced")),
        r#"[1,2,   "spaced",    4]"#,
    );

    // Test replacing nested array element
    check_array_replace(
        r#"[
                [1, 2, 3],
                [4, 5, 6],
                [7, 8, 9]
            ]"#,
        1,
        &[],
        Some(json!(["a", "b", "c", "d"])),
        r#"[
                [1, 2, 3],
                [
                    "a",
                    "b",
                    "c",
                    "d"
                ],
                [7, 8, 9]
            ]"#,
    );

    // Test with multiline block comments
    check_array_replace(
        r#"[
                /*
                 * This is a
                 * multiline comment
                 */
                "first",
                "second"
            ]"#,
        0,
        &[],
        Some(json!("updated")),
        r#"[
                /*
                 * This is a
                 * multiline comment
                 */
                "updated",
                "second"
            ]"#,
    );

    // Test replacing with null
    check_array_replace(
        r#"[true, false, true]"#,
        1,
        &[],
        Some(json!(null)),
        r#"[true, null, true]"#,
    );

    // Test single element array
    check_array_replace(
        r#"[42]"#,
        0,
        &[],
        Some(json!({"answer": 42})),
        r#"[{ "answer": 42 }]"#,
    );

    // Test array with only comments
    check_array_replace(
        r#"[
                // Comment 1
                // Comment 2
                // Comment 3
            ]"#
        .unindent(),
        10,
        &[],
        Some(json!(123)),
        r#"[
                // Comment 1
                // Comment 2
                // Comment 3
                123
            ]"#
        .unindent(),
    );

    check_array_replace(
        r#"[
                {
                    "key": "value"
                },
                {
                    "key": "value2"
                }
            ]"#
        .unindent(),
        0,
        &[],
        None,
        r#"[
                {
                    "key": "value2"
                }
            ]"#
        .unindent(),
    );

    check_array_replace(
        r#"[
                {
                    "key": "value"
                },
                {
                    "key": "value2"
                },
                {
                    "key": "value3"
                },
            ]"#
        .unindent(),
        1,
        &[],
        None,
        r#"[
                {
                    "key": "value"
                },
                {
                    "key": "value3"
                },
            ]"#
        .unindent(),
    );

    check_array_replace(
        r#""#,
        2,
        &[],
        Some(json!(42)),
        r#"[
                42
            ]"#
        .unindent(),
    );

    check_array_replace(
        r#""#,
        2,
        &["foo", "bar"],
        Some(json!(42)),
        r#"[
                {
                    "foo": {
                        "bar": 42
                    }
                }
            ]"#
        .unindent(),
    );
}

#[test]
fn array_append() {
    #[track_caller]
    fn check_array_append(input: impl ToString, value: Value, expected: impl ToString) {
        let input = input.to_string();
        let result = append_top_level_array_value_in_json_text(&input, &value, 4);
        let mut result_str = input;
        result_str.replace_range(result.0, &result.1);
        pretty_assertions::assert_eq!(expected.to_string(), result_str);
    }
    check_array_append(r#"[1, 3, 3]"#, json!(4), r#"[1, 3, 3, 4]"#);
    check_array_append(r#"[1, 3, 3,]"#, json!(4), r#"[1, 3, 3, 4]"#);
    check_array_append(r#"[1, 3, 3   ]"#, json!(4), r#"[1, 3, 3, 4]"#);
    check_array_append(r#"[1, 3, 3,   ]"#, json!(4), r#"[1, 3, 3, 4]"#);
    check_array_append(
        r#"[
                1,
                2,
                3
            ]"#
        .unindent(),
        json!(4),
        r#"[
                1,
                2,
                3,
                4
            ]"#
        .unindent(),
    );
    check_array_append(
        r#"[
                1,
                2,
                3,
            ]"#
        .unindent(),
        json!(4),
        r#"[
                1,
                2,
                3,
                4
            ]"#
        .unindent(),
    );
    check_array_append(
        r#"[
                1,
                2,
                3,
            ]"#
        .unindent(),
        json!({"foo": "bar", "baz": "qux"}),
        r#"[
                1,
                2,
                3,
                {
                    "foo": "bar",
                    "baz": "qux"
                }
            ]"#
        .unindent(),
    );
    check_array_append(
        r#"[ 1, 2, 3, ]"#.unindent(),
        json!({"foo": "bar", "baz": "qux"}),
        r#"[ 1, 2, 3, { "foo": "bar", "baz": "qux" }]"#.unindent(),
    );
    check_array_append(
        r#"[]"#,
        json!({"foo": "bar"}),
        r#"[
                {
                    "foo": "bar"
                }
            ]"#
        .unindent(),
    );

    // Test with comments between array elements
    check_array_append(
        r#"[
                1,
                // Comment between elements
                2,
                /* Block comment */ 3
            ]"#
        .unindent(),
        json!(4),
        r#"[
                1,
                // Comment between elements
                2,
                /* Block comment */ 3,
                4
            ]"#
        .unindent(),
    );

    // Test with trailing comment on last element
    check_array_append(
        r#"[
                1,
                2,
                3 // Trailing comment
            ]"#
        .unindent(),
        json!("new"),
        r#"[
                1,
                2,
                3 // Trailing comment
            ,
                "new"
            ]"#
        .unindent(),
    );

    // Test empty array with comments
    check_array_append(
        r#"[
                // Empty array with comment
            ]"#
        .unindent(),
        json!("first"),
        r#"[
                // Empty array with comment
                "first"
            ]"#
        .unindent(),
    );

    // Test with multiline block comment at end
    check_array_append(
        r#"[
                1,
                2
                /*
                 * This is a
                 * multiline comment
                 */
            ]"#
        .unindent(),
        json!(3),
        r#"[
                1,
                2
                /*
                 * This is a
                 * multiline comment
                 */
            ,
                3
            ]"#
        .unindent(),
    );

    // Test with deep indentation
    check_array_append(
        r#"[
                1,
                    2,
                        3
            ]"#
        .unindent(),
        json!("deep"),
        r#"[
                1,
                    2,
                        3,
                        "deep"
            ]"#
        .unindent(),
    );

    // Test with no spacing
    check_array_append(r#"[1,2,3]"#, json!(4), r#"[1,2,3, 4]"#);

    // Test appending complex nested structure
    check_array_append(
        r#"[
                {"a": 1},
                {"b": 2}
            ]"#
        .unindent(),
        json!({"c": {"nested": [1, 2, 3]}}),
        r#"[
                {"a": 1},
                {"b": 2},
                {
                    "c": {
                        "nested": [
                            1,
                            2,
                            3
                        ]
                    }
                }
            ]"#
        .unindent(),
    );

    // Test array ending with comment after bracket
    check_array_append(
        r#"[
                1,
                2,
                3
            ] // Comment after array"#
            .unindent(),
        json!(4),
        r#"[
                1,
                2,
                3,
                4
            ] // Comment after array"#
            .unindent(),
    );

    // Test with inconsistent element formatting
    check_array_append(
        r#"[1,
               2,
                    3,
            ]"#
        .unindent(),
        json!(4),
        r#"[1,
               2,
                    3,
                    4
            ]"#
        .unindent(),
    );

    // Test appending to single-line array with trailing comma
    check_array_append(
        r#"[1, 2, 3,]"#,
        json!({"key": "value"}),
        r#"[1, 2, 3, { "key": "value" }]"#,
    );

    // Test appending null value
    check_array_append(r#"[true, false]"#, json!(null), r#"[true, false, null]"#);

    // Test appending to array with only comments
    check_array_append(
        r#"[
                // Just comments here
                // More comments
            ]"#
        .unindent(),
        json!(42),
        r#"[
                // Just comments here
                // More comments
                42
            ]"#
        .unindent(),
    );

    check_array_append(
        r#""#,
        json!(42),
        r#"[
                42
            ]"#
        .unindent(),
    )
}

#[test]
fn object_replace_escapes_new_key() {
    // An object that already has a key: an empty one takes the nested-construction path.
    let single_line = r#"{"theme": "One Dark"}"#;
    let multi_line = "{\n    \"theme\": \"One Dark\"\n}";
    let key = r#"/home/me/say "hi" C:\x"#;

    for input in [single_line, multi_line] {
        let mut text = input.to_string();
        let (range, replacement) =
            replace_value_in_json_text(&text, &[key], 4, Some(&json!("One Light")), None);
        text.replace_range(range, &replacement);

        let parsed: Value = serde_json::from_str(&text)
            .expect("a folder name carrying a quote must not break settings.json");
        pretty_assertions::assert_eq!(parsed, json!({ "theme": "One Dark", key: "One Light" }));
    }
}

#[test]
fn object_remove_and_rename_find_an_escaped_key_by_its_own_range() {
    let key = "say \"hi\"";
    let input = format!(
        "{{{}: \"V\", \"theme\": \"One Dark\"}}",
        serde_json::to_string(key).unwrap()
    );

    let mut removed = input.clone();
    let (range, replacement) = replace_value_in_json_text(&removed, &[key], 4, None, None);
    removed.replace_range(range, &replacement);
    let parsed: Value = serde_json::from_str(&removed).expect("removal must leave valid JSON");
    pretty_assertions::assert_eq!(parsed, json!({ "theme": "One Dark" }));

    let mut renamed = input;
    let (range, replacement) =
        replace_value_in_json_text(&renamed, &[key], 4, Some(&json!("V2")), Some("plain"));
    renamed.replace_range(range, &replacement);
    let parsed: Value = serde_json::from_str(&renamed).expect("rename must leave valid JSON");
    pretty_assertions::assert_eq!(parsed, json!({ "plain": "V2", "theme": "One Dark" }));
}

#[test]
fn test_infer_json_indent_size() {
    let json_2_spaces = r#"{
  "key1": "value1",
  "nested": {
    "key2": "value2",
    "array": [
      1,
      2,
      3
    ]
  }
}"#;
    assert_eq!(infer_json_indent_size(json_2_spaces), 2);

    let json_4_spaces = r#"{
    "key1": "value1",
    "nested": {
        "key2": "value2",
        "array": [
            1,
            2,
            3
        ]
    }
}"#;
    assert_eq!(infer_json_indent_size(json_4_spaces), 4);

    let json_8_spaces = r#"{
        "key1": "value1",
        "nested": {
                "key2": "value2"
        }
}"#;
    assert_eq!(infer_json_indent_size(json_8_spaces), 8);

    let json_single_line = r#"{"key": "value", "nested": {"inner": "data"}}"#;
    assert_eq!(infer_json_indent_size(json_single_line), 2);

    let json_empty = r#"{}"#;
    assert_eq!(infer_json_indent_size(json_empty), 2);

    let json_array = r#"[
  {
    "id": 1,
    "name": "first"
  },
  {
    "id": 2,
    "name": "second"
  }
]"#;
    assert_eq!(infer_json_indent_size(json_array), 2);

    let json_mixed = r#"{
  "a": {
    "b": {
        "c": "value"
    }
  },
  "d": "value2"
}"#;
    assert_eq!(infer_json_indent_size(json_mixed), 2);
}

#[test]
fn test_parse_json_with_comments_rejects_trailing_content() {
    let valid = r#"
            // comment
            [{"label": "a"}]
        "#;
    parse_json_with_comments::<Vec<Value>>(valid).unwrap();

    let trailing = r#"
            [{"label": "a"}]
            [{"label": "b"}]
        "#;
    parse_json_with_comments::<Vec<Value>>(trailing).unwrap_err();
}
