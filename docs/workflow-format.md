# Local workflow files

The console reads a single-line YAML subset from `~/.ownterm/workflows`. Use `ownterm-tui workflow add` for standard files. Use your editor for custom fields or formatting. No command runs while the console lists or writes these files.

```yaml
---
name: "Show branch"
command: "git branch --list \"{{branch}}\""
description: "Filter branch names"
arguments:
  - name: branch
    arg_type: Text
    description: "Value for branch"
---
```

- Titles may contain Unicode letters and digits. They must be unique across YAML files, including after lowercasing. Paths, control characters and titles without letters or digits are invalid.
- Use quoted strings for special characters. In a double-quoted YAML string, escape a literal double quote as `\"` and backslash as `\\`. In a single-quoted string, double a literal single quote. Block strings, unsupported keys and repeated fields are rejected.
- Name arguments with ASCII letters, digits and underscores, beginning with a letter or underscore. Declare each placeholder once in order of first appearance. Triple braces such as `{{{.Name}}}` preserve a template for an external program. Repeated double-brace placeholders refer to the same argument.
- Quoting a YAML field protects the file format. It does not escape an argument for a shell. Review the expanded command and treat untrusted values as unsafe. The console storage tests do not establish safe substitution in the desktop command palette or slash menu.

The console skips malformed documents at file granularity when listing. If a valid file seems missing, check every document in it. A duplicate title across valid documents fails the list. Resolve duplicates manually. An update locates the title even in a renamed file. The writer preserves other documents, refuses to regenerate a customized body and checks for changed content before replacing a file.

Concurrent OwnTerm writers coordinate through a directory lock. A stale update detected while waiting must be retried after reviewing the current file. External editors do not necessarily honor this lock. Avoid simultaneous saves from external tools, which could still race the final replacement.

Run `cargo test --locked -p ownterm_provider --lib workflows::` for the file tests. Desktop verification still requires both command search and the slash menu on each shell, including empty input, Unicode, quotes, literal metacharacters, executable fragments and an editable expansion before execution.
