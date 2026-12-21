//! Local command workflows stored as YAML under `~/.ownterm/workflows`.
//!
//! The desktop command search and the `/` menu already load that directory.
//! This module writes the same document shape, including `{{argument}}`
//! placeholders, without a Warp Drive catalog.

use std::collections::HashSet;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};

use crate::private_file;

/// One command workflow. Argument names come from `{{name}}` placeholders.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalWorkflow {
    pub name: String,
    pub command: String,
    pub description: String,
    pub arguments: Vec<String>,
}

impl LocalWorkflow {
    pub fn new(
        name: impl Into<String>,
        command: impl Into<String>,
        description: impl Into<String>,
    ) -> anyhow::Result<Self> {
        let name = name.into();
        let command = command.into();
        let description = description.into();
        validate_field("name", &name)?;
        validate_field("command", &command)?;
        validate_field("description", &description)?;
        if name.contains('/') || name.contains('\\') || name.contains("..") {
            bail!("name must be a title, not a path");
        }
        let name = name.trim().to_owned();
        file_stem(&name)?;
        Ok(Self {
            arguments: argument_names(command.trim())?,
            name,
            command: command.trim().to_owned(),
            description: description.trim().to_owned(),
        })
    }
}

/// `~/.ownterm/workflows`.
pub fn default_workflows_dir() -> anyhow::Result<PathBuf> {
    private_file::managed_dir("workflows")
}

/// Updates one named workflow without replacing edits made while waiting for the directory lock.
pub fn write_local_workflow(dir: &Path, workflow: &LocalWorkflow) -> anyhow::Result<PathBuf> {
    let before = find_existing(dir, &workflow.name)?;
    commit_workflow(dir, workflow, before.as_ref())
}

fn commit_workflow(
    dir: &Path,
    workflow: &LocalWorkflow,
    before: Option<&Existing>,
) -> anyhow::Result<PathBuf> {
    let replacement = format_body(workflow)?;
    let _lock = private_file::lock_directory(dir)?;
    let current = find_existing(dir, &workflow.name)?;
    if before.map(|item| (&item.path, &item.workflow))
        != current.as_ref().map(|item| (&item.path, &item.workflow))
        && !current
            .as_ref()
            .is_some_and(|item| item.workflow == *workflow)
    {
        bail!("workflow changed concurrently; reload it before saving");
    }
    let (path, expected, updated) = if let Some(item) = current {
        if item.workflow == *workflow {
            return Ok(item.path);
        }
        let body = format_body(&item.workflow)?;
        ensure!(
            item.text.matches(&body).count() == 1,
            "custom workflow formatting or metadata in {}; edit the file directly",
            item.path.display()
        );
        let updated = item.text.replacen(&body, &replacement, 1);
        ensure!(
            parse_workflow_file(&updated)?
                .iter()
                .any(|entry| entry == workflow),
            "workflow update could not be verified"
        );
        (item.path, Some(item.text), updated)
    } else {
        (
            destination(dir, &workflow.name)?,
            None,
            format_workflow_file(std::slice::from_ref(workflow))?,
        )
    };
    save_if_unchanged(&path, expected.as_deref(), &updated)?;
    Ok(path)
}

fn save_if_unchanged(path: &Path, expected: Option<&str>, updated: &str) -> anyhow::Result<()> {
    private_file::replace(path, |file| {
        file.write_all(updated.as_bytes())?;
        private_file::check_destination(path)?;
        let unchanged = match expected {
            Some(original) => fs::read_to_string(path)? == original,
            None => !path.try_exists()?,
        };
        ensure!(
            unchanged,
            "workflow changed concurrently; reload it before saving"
        );
        Ok(())
    })
}

struct Existing {
    path: PathBuf,
    text: String,
    workflow: LocalWorkflow,
}

fn find_existing(dir: &Path, name: &str) -> anyhow::Result<Option<Existing>> {
    let mut existing = None;
    let key = name.to_lowercase();
    for path in workflow_paths(dir)? {
        let text = fs::read_to_string(&path)?;
        let docs = match parse_documents(&text) {
            Ok(docs) => docs,
            Err(_) => {
                let names_target = text.lines().any(|line| {
                    line.strip_prefix("name:")
                        .and_then(|value| parse_scalar(value.trim()).ok())
                        .is_some_and(|title| title.trim().to_lowercase() == key)
                });
                ensure!(
                    !names_target,
                    "repair malformed workflow in {} before saving",
                    path.display()
                );
                continue;
            }
        };
        let mut matches = docs
            .into_iter()
            .filter(|doc| doc.name.to_lowercase() == key);
        if let Some(workflow) = matches.next() {
            ensure!(
                existing.is_none() && matches.next().is_none() && workflow.name == name,
                "duplicate workflow title in {}",
                path.display()
            );
            existing = Some(Existing {
                path,
                text,
                workflow,
            });
        }
    }
    Ok(existing)
}

fn workflow_paths(dir: &Path) -> anyhow::Result<Vec<PathBuf>> {
    if !dir.try_exists()? {
        return Ok(Vec::new());
    }
    ensure!(
        dir.symlink_metadata()?.is_dir(),
        "expected workflow directory"
    );
    let mut paths = Vec::new();
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        if entry.file_type()?.is_file() && entry.file_name().to_str().is_some_and(is_yaml_file) {
            paths.push(entry.path());
        }
    }
    paths.sort();
    Ok(paths)
}

/// Reads valid workflow files. A missing directory is empty. Duplicate titles are ambiguous.
pub fn list_local_workflows(dir: &Path) -> anyhow::Result<Vec<LocalWorkflow>> {
    let mut workflows = Vec::new();
    for path in workflow_paths(dir)? {
        let text = fs::read_to_string(&path)
            .with_context(|| format!("failed to read {}", path.display()))?;
        if let Ok(docs) = parse_documents(&text) {
            workflows.extend(docs);
        }
    }
    ensure_unique(&workflows)?;
    workflows.sort_by_cached_key(|workflow| workflow.name.to_lowercase());
    Ok(workflows)
}

fn ensure_unique(workflows: &[LocalWorkflow]) -> anyhow::Result<()> {
    let mut seen = HashSet::new();
    for workflow in workflows {
        ensure!(
            seen.insert(workflow.name.to_lowercase()),
            "duplicate workflow title: {}",
            workflow.name
        );
    }
    Ok(())
}

pub fn format_workflow_file(workflows: &[LocalWorkflow]) -> anyhow::Result<String> {
    if workflows.is_empty() {
        bail!("a workflow file needs at least one command");
    }
    ensure_unique(workflows)?;
    let mut text = String::new();
    for workflow in workflows {
        text.push_str("---\n");
        text.push_str(&format_body(workflow)?);
        text.push_str("---\n");
    }
    Ok(text)
}

pub fn parse_workflow_file(text: &str) -> anyhow::Result<Vec<LocalWorkflow>> {
    let workflows = parse_documents(text)?;
    ensure_unique(&workflows)?;
    Ok(workflows)
}

fn parse_documents(text: &str) -> anyhow::Result<Vec<LocalWorkflow>> {
    let mut workflows = Vec::new();
    let mut current: Vec<&str> = Vec::new();
    let flush = |lines: &[&str], workflows: &mut Vec<LocalWorkflow>| -> anyhow::Result<()> {
        if lines.iter().all(|line| line.trim().is_empty()) {
            return Ok(());
        }
        if let Some(workflow) = parse_document(lines)? {
            workflows.push(workflow);
        }
        Ok(())
    };
    for line in text.lines() {
        if line.trim_end() == "---" {
            flush(&current, &mut workflows)?;
            current.clear();
        } else {
            current.push(line);
        }
    }
    flush(&current, &mut workflows)?;
    Ok(workflows)
}

fn format_body(workflow: &LocalWorkflow) -> anyhow::Result<String> {
    ensure!(
        LocalWorkflow::new(&workflow.name, &workflow.command, &workflow.description)? == *workflow,
        "workflow fields and arguments must match the command"
    );
    let mut text = format!(
        "name: {}\ncommand: {}\ndescription: {}\n",
        quote(&workflow.name),
        quote(&workflow.command),
        quote(&workflow.description),
    );
    if workflow.arguments.is_empty() {
        text.push_str("arguments: []\n");
    } else {
        text.push_str("arguments:\n");
        for argument in &workflow.arguments {
            text.push_str(&format!(
                "  - name: {argument}\n    arg_type: Text\n    description: {}\n",
                quote(&format!("Value for {argument}")),
            ));
        }
    }
    Ok(text)
}

fn parse_document(lines: &[&str]) -> anyhow::Result<Option<LocalWorkflow>> {
    let mut name = None;
    let mut command = None;
    let mut description = None;
    let mut declared = Vec::new();
    let mut keys = HashSet::new();
    let mut in_arguments = false;
    let mut fields = HashSet::new();
    for line in lines {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let (key, value) = line
            .split_once(':')
            .context("expected workflow key: value")?;
        let value = value.trim();
        if key.starts_with(' ') {
            ensure!(in_arguments, "unexpected nested workflow field");
            if key == "  - name" {
                fields.clear();
                declared.push(parse_scalar(value)?);
            } else {
                ensure!(
                    !declared.is_empty()
                        && matches!(key, "    arg_type" | "    description")
                        && fields.insert(key),
                    "unexpected or repeated argument field"
                );
                let field = parse_scalar(value)?;
                ensure!(
                    key != "    arg_type" || field == "Text",
                    "unsupported argument type"
                );
            }
            continue;
        }
        ensure!(keys.insert(key), "repeated workflow field: {key}");
        in_arguments = false;
        match key {
            "name" => name = Some(parse_scalar(value)?),
            "command" => command = Some(parse_scalar(value)?),
            "description" => description = Some(parse_scalar(value)?),
            "arguments" if value.is_empty() || value == "[]" => in_arguments = value.is_empty(),
            _ => bail!("unsupported workflow field: {key}"),
        }
    }
    if keys.is_empty() {
        return Ok(None);
    }
    let workflow = LocalWorkflow::new(
        name.context("missing workflow name")?,
        command.context("missing workflow command")?,
        description.unwrap_or_default(),
    )?;
    if keys.contains("arguments") {
        ensure!(
            declared == workflow.arguments,
            "argument declarations must match command placeholders"
        );
    }
    Ok(Some(workflow))
}

fn check_tail(tail: &str) -> anyhow::Result<()> {
    ensure!(
        tail.is_empty() || tail.starts_with(' ') && tail.trim_start().starts_with('#'),
        "unexpected text after workflow string"
    );
    Ok(())
}

fn parse_scalar(value: &str) -> anyhow::Result<String> {
    let mut chars = value.chars();
    match chars.next() {
        Some('"') => {
            let mut out = String::new();
            let mut escaped = false;
            let mut closed = false;
            for ch in chars.by_ref() {
                if escaped {
                    let decoded = match ch {
                        '\\' => '\\',
                        '"' => '"',
                        'n' => '\n',
                        'r' => '\r',
                        't' => '\t',
                        other => bail!("unknown escape \\{other} in workflow YAML"),
                    };
                    if decoded.is_control() {
                        bail!("workflow fields must be a single line");
                    }
                    out.push(decoded);
                    escaped = false;
                } else if ch == '\\' {
                    escaped = true;
                } else if ch == '"' {
                    closed = true;
                    break;
                } else {
                    out.push(ch);
                }
            }
            if !closed || escaped {
                bail!("workflow string is missing a closing quote");
            }
            check_tail(chars.as_str())?;
            Ok(out)
        }
        Some('\'') => {
            let mut out = String::new();
            let mut iter = chars.peekable();
            let mut closed = false;
            while let Some(ch) = iter.next() {
                if ch == '\'' {
                    if iter.peek() == Some(&'\'') {
                        iter.next();
                        out.push('\'');
                    } else {
                        closed = true;
                        break;
                    }
                } else {
                    out.push(ch);
                }
            }
            if !closed {
                bail!("workflow string is missing a closing quote");
            }
            check_tail(&iter.collect::<String>())?;
            Ok(out)
        }
        _ => {
            ensure!(
                !value.starts_with(['|', '>', '[', '{', '&', '*', '!', '#', '%', '@', '`'])
                    && !value.contains(": ")
                    && !value.contains(" #")
                    && !value.starts_with("- ")
                    && !value.starts_with("? ")
                    && !value.ends_with(':')
                    && !matches!(
                        value.to_ascii_lowercase().as_str(),
                        "null" | "~" | "false" | "true"
                    ),
                "quote ambiguous YAML scalars in workflows"
            );
            Ok(value.to_owned())
        }
    }
}

fn destination(dir: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let stem = file_stem(name)?;
    for index in 0..50 {
        let file_name = if index == 0 {
            format!("{stem}.yaml")
        } else {
            format!("{stem}-{index}.yaml")
        };
        let path = dir.join(file_name);
        private_file::check_destination(&path)?;
        if !path.try_exists()? {
            return Ok(path);
        }
    }
    bail!("could not find a free file name for {name}");
}

fn file_stem(name: &str) -> anyhow::Result<String> {
    let mut stem = String::new();
    let mut pending_dash = false;
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            if pending_dash && !stem.is_empty() {
                stem.push('-');
            }
            pending_dash = false;
            stem.extend(ch.to_lowercase());
        } else {
            pending_dash = true;
        }
    }
    if stem.is_empty() {
        bail!("name needs a letter or digit");
    }
    Ok(stem)
}

fn argument_names(command: &str) -> anyhow::Result<Vec<String>> {
    let mut names = Vec::new();
    let mut rest = command;
    while let Some(start) = rest.find("{{") {
        let token = &rest[start..];
        if let Some(escaped) = token.strip_prefix("{{{") {
            let (literal, tail) = escaped
                .split_once("}}}")
                .context("unclosed escaped argument")?;
            ensure!(
                !literal.is_empty() && !literal.contains(['{', '}']),
                "invalid escaped argument"
            );
            rest = tail;
            continue;
        }
        rest = &token[2..];
        let end = rest.find("}}").context("unclosed workflow argument")?;
        let name = &rest[..end];
        ensure!(is_argument_name(name), "invalid workflow argument");
        if !names.iter().any(|existing| existing == name) {
            names.push(name.to_owned());
        }
        rest = &rest[end + 2..];
    }
    Ok(names)
}

fn is_argument_name(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if first.is_ascii_alphabetic() || first == '_' => {}
        _ => return false,
    }
    chars.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn validate_field(key: &str, value: &str) -> anyhow::Result<()> {
    if key != "description" && value.trim().is_empty() {
        bail!("{key} must not be empty");
    }
    if value
        .chars()
        .any(|ch| ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}'))
    {
        bail!("{key} must be a single line");
    }
    Ok(())
}

fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

fn is_yaml_file(file_name: &str) -> bool {
    let lower = file_name.to_ascii_lowercase();
    lower.ends_with(".yaml") || lower.ends_with(".yml")
}

#[cfg(test)]
#[path = "workflows_tests.rs"]
mod tests;
