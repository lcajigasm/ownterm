use std::fs;

use super::{
    LocalWorkflow, format_workflow_file, list_local_workflows, parse_workflow_file,
    write_local_workflow,
};

#[test]
fn a_saved_workflow_round_trips_with_its_argument() {
    let workflow = LocalWorkflow::new(
        "Checkout",
        r#"git checkout "{{branch}}" && echo "ok""#,
        "Switch branch",
    )
    .unwrap();
    assert_eq!(workflow.arguments, vec!["branch".to_owned()]);

    let text = format_workflow_file(std::slice::from_ref(&workflow)).unwrap();
    assert!(!text.to_ascii_lowercase().contains("api_key"));
    assert!(text.contains("arg_type: Text"));
    let parsed = parse_workflow_file(&text).unwrap();
    assert_eq!(parsed, vec![workflow]);
}

#[test]
fn the_documented_example_loads() {
    let text = r#"---
name: "Git status"
command: "git status --short"
description: "Show the working tree status"
arguments: []
---
"#;
    let parsed = parse_workflow_file(text).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "Git status");
    assert_eq!(parsed[0].command, "git status --short");
    assert!(parsed[0].arguments.is_empty());
}

#[test]
fn write_lists_and_updates_without_clobbering_another_file() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("workflows");

    let status = LocalWorkflow::new("Git status", "git status --short", "Working tree").unwrap();
    let path = write_local_workflow(&dir, &status).unwrap();
    assert_eq!(path.file_name().unwrap(), "git-status.yaml");

    fs::write(dir.join("notes.txt"), "not a workflow").unwrap();
    fs::write(dir.join("broken.yaml"), "name: only\n").unwrap();

    let checkout = LocalWorkflow::new("Checkout", "git checkout {{branch}}", "").unwrap();
    let other = write_local_workflow(&dir, &checkout).unwrap();
    assert_ne!(path, other);

    let updated = LocalWorkflow::new("Git status", "git status", "Short status").unwrap();
    let updated_path = write_local_workflow(&dir, &updated).unwrap();
    assert_eq!(updated_path, path);

    let listed = list_local_workflows(&dir).unwrap();
    assert_eq!(
        listed
            .iter()
            .map(|workflow| workflow.command.as_str())
            .collect::<Vec<_>>(),
        vec!["git checkout {{branch}}", "git status"]
    );
    assert_eq!(listed[0].arguments, vec!["branch".to_owned()]);

    assert!(
        list_local_workflows(&tmp.path().join("missing"))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn names_and_commands_that_are_not_a_title_are_rejected() {
    assert!(LocalWorkflow::new("", "git status", "").is_err());
    assert!(LocalWorkflow::new("Git", "", "").is_err());
    assert!(LocalWorkflow::new("../secret", "git status", "").is_err());
    assert!(LocalWorkflow::new("a/b", "git status", "").is_err());
    assert!(LocalWorkflow::new("Git", "git status\nid", "").is_err());
    assert!(LocalWorkflow::new("***", "git status", "").is_err());
}

#[test]
fn two_placeholders_are_kept_in_order_once() {
    let workflow =
        LocalWorkflow::new("Deploy", "ship {{env}} {{env}} {{region}}", "Roll out").unwrap();
    assert_eq!(
        workflow.arguments,
        vec!["env".to_owned(), "region".to_owned()]
    );
}

#[test]
fn single_quoted_yaml_preserves_escaped_quotes() {
    let text = "---\nname: 'It''s a test'\ncommand: 'echo ''hello'''\ndescription: 'Won''t truncate'\n---\n";
    let parsed = parse_workflow_file(text).unwrap();
    assert_eq!(parsed.len(), 1);
    assert_eq!(parsed[0].name, "It's a test");
    assert_eq!(parsed[0].command, "echo 'hello'");
    assert_eq!(parsed[0].description, "Won't truncate");
}

#[test]
fn ambiguous_yaml_is_rejected_as_a_whole() {
    for document in [
        "name: example\ncommand: first\ncommand: second",
        "name: example\nname: duplicate\ncommand: echo",
        "name: example\ncommand: \"ok\"; unexpected",
        "name: example\ncommand: 'ok'with tail",
        "name: example\ncommand: echo # comment",
        "name: example\ncommand: |\n  first\n  second",
        "name: example\ncommand: *ref",
        "name: example\ncommand: ls\n  command: pwd",
        "name: only",
        "command: ls",
        "name: example\ncommand: ls\n---\nname: orphan",
        "name: example\ncommand: ls\n---\nname: EXAMPLE\ncommand: pwd",
        "name: example\ncommand: echo {{value}}\narguments: []",
        "name: example\ncommand: echo {{value}}\narguments:\n  - name: wrong",
        "name: example\ncommand: echo {{value}}\narguments:\n  - name: value\n    arg_type: Text\n    arg_type: Text",
    ] {
        assert!(parse_workflow_file(document).is_err(), "{document}");
    }
    let valid = "name: 'Ok' # title\ncommand: \"echo #literal\" # comment";
    assert_eq!(
        parse_workflow_file(valid).unwrap()[0].command,
        "echo #literal"
    );
}

#[test]
fn invalid_public_fields_cannot_inject_yaml() {
    let tmp = tempfile::tempdir().unwrap();
    let mut workflow = LocalWorkflow::new("One", "echo {{text}}", "").unwrap();
    workflow.arguments[0] = "text\ncommand: other".into();
    assert!(write_local_workflow(tmp.path(), &workflow).is_err());
    assert_eq!(tmp.path().read_dir().unwrap().count(), 0);
    for command in ["echo {{", "echo {{}}", "echo {{x y}}", "echo {{{arg}}"] {
        assert!(LocalWorkflow::new("One", command, "").is_err(), "{command}");
    }
}

#[test]
fn unicode_and_escaped_templates_round_trip_without_execution() {
    let tmp = tempfile::tempdir().unwrap();
    let command = r#"printf '%s' "" '{{{.Name}}}' "{{arg}}" '&;|$()' '東京 🚀'"#;
    let workflow = LocalWorkflow::new("東京", command, "¡Prueba!").unwrap();
    assert_eq!(workflow.arguments, ["arg"]);
    write_local_workflow(tmp.path(), &workflow).unwrap();
    assert_eq!(list_local_workflows(tmp.path()).unwrap(), [workflow]);
}

#[test]
fn updating_a_renamed_multi_document_file_preserves_siblings_and_comments() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("other.yml");
    let existing = LocalWorkflow::new("Status", "git status", "").unwrap();
    let sibling = "# notes\nname: 'Other'\ncommand: 'echo hello' # untouched\n---\n";
    let original = format_workflow_file(&[existing]).unwrap();
    fs::write(&path, format!("{sibling}{original}")).unwrap();
    let changed = LocalWorkflow::new("Status", "git status -s", "").unwrap();
    assert_eq!(write_local_workflow(tmp.path(), &changed).unwrap(), path);
    let text = fs::read_to_string(path).unwrap();
    assert!(text.starts_with(sibling));
    assert_eq!(parse_workflow_file(&text).unwrap()[1], changed);
    assert!(!tmp.path().join("status.yaml").exists());
}

#[test]
fn duplicate_names_across_files_never_replace_either_definition() {
    let tmp = tempfile::tempdir().unwrap();
    let workflow = LocalWorkflow::new("Build", "cargo build", "").unwrap();
    let first = write_local_workflow(tmp.path(), &workflow).unwrap();
    let second = tmp.path().join("other.YML");
    fs::write(&second, "name: BUILD\ncommand: make").unwrap();
    let changed = LocalWorkflow::new("Build", "cargo check", "").unwrap();
    assert!(list_local_workflows(tmp.path()).is_err());
    assert!(write_local_workflow(tmp.path(), &changed).is_err());
    assert!(format_workflow_file(&[workflow.clone(), changed]).is_err());
    assert_eq!(
        parse_workflow_file(&fs::read_to_string(first).unwrap()).unwrap(),
        [workflow]
    );
    assert_eq!(
        fs::read_to_string(second).unwrap(),
        "name: BUILD\ncommand: make"
    );
}

#[test]
fn malformed_or_custom_documents_are_never_silently_overwritten() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("user.yml");
    let workflow = LocalWorkflow::new("Example", "git status", "").unwrap();
    for original in [
        "name: Example\ncommand: 'unfinished",
        "name: Example\ncommand: echo\nmetadata: anything",
        "name: Example\ncommand: 'echo {{x}}'\narguments:\n  - name: x\n    description: 'Custom prompt'",
    ] {
        fs::write(&path, original).unwrap();
        assert!(write_local_workflow(tmp.path(), &workflow).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        assert!(!tmp.path().join("example.yaml").exists());
    }
}

#[test]
fn stale_writes_do_not_replace_newer_edits_or_new_files() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("example.yaml");
    fs::write(&path, "edited").unwrap();
    for expected in [None, Some("stale")] {
        assert!(super::save_if_unchanged(&path, expected, "new").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "edited");
    }
}

#[test]
fn parallel_updates_to_siblings_survive_the_directory_lock() {
    use std::sync::Barrier;
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("combined.yaml");
    let entries = (0..8)
        .map(|id| LocalWorkflow::new(format!("Job {id}"), "old", "").unwrap())
        .collect::<Vec<_>>();
    fs::write(&path, format_workflow_file(&entries).unwrap()).unwrap();
    let gate = Barrier::new(entries.len());
    std::thread::scope(|scope| {
        for entry in &entries {
            let dir = tmp.path();
            let gate = &gate;
            scope.spawn(move || {
                let changed = LocalWorkflow::new(&entry.name, "new", "").unwrap();
                gate.wait();
                write_local_workflow(dir, &changed).unwrap();
            });
        }
    });
    let updated = list_local_workflows(tmp.path()).unwrap();
    assert_eq!(updated.len(), entries.len());
    assert!(updated.iter().all(|item| item.command == "new"));
}

#[test]
fn overlapping_edits_to_the_same_command_require_reloading() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let original = LocalWorkflow::new("Build", "cargo build", "").unwrap();
    let first = LocalWorkflow::new("Build", "cargo check", "").unwrap();
    let second = LocalWorkflow::new("Build", "cargo test", "").unwrap();
    write_local_workflow(dir, &original).unwrap();
    let snapshot = super::find_existing(dir, "Build").unwrap();
    write_local_workflow(dir, &first).unwrap();
    assert!(super::commit_workflow(dir, &second, snapshot.as_ref()).is_err());
    assert_eq!(list_local_workflows(dir).unwrap(), [first]);
}

#[test]
fn stem_collisions_do_not_hide_the_original_after_a_file_is_removed() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let first = LocalWorkflow::new("Git-status", "one", "").unwrap();
    let second = LocalWorkflow::new("Git status", "two", "").unwrap();
    let first_path = write_local_workflow(dir, &first).unwrap();
    let second_path = write_local_workflow(dir, &second).unwrap();
    assert_ne!(first_path, second_path);
    fs::remove_file(first_path).unwrap();
    let updated = LocalWorkflow::new("Git status", "updated", "").unwrap();
    assert_eq!(write_local_workflow(dir, &updated).unwrap(), second_path);
    assert_eq!(list_local_workflows(dir).unwrap(), [updated]);
}
