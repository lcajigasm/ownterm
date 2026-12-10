#!/usr/bin/env python3
"""
Gate all `use crate::cloud_object::` and `use super::cloud_object::` imports
with `#[cfg(feature = "cloud_objects")]`.
"""

import os
import re
import sys

ROOT = os.path.dirname(os.path.abspath(__file__))
SRC = os.path.join(ROOT, "app/src")
GATE = '#[cfg(feature = "cloud_objects")]'

CLOUD_IMPORT_RE = re.compile(r'^(use\s+(?:crate|super)::cloud_object::)')

def is_gated(lines, line_idx):
    """Check if the line at line_idx already has #[cfg(feature = "cloud_objects")] above it."""
    if line_idx < 0:
        return False
    prev_line = lines[line_idx].strip()
    if prev_line == GATE:
        return True
    # Check if it's a multi-line cfg block that started before
    # Look for patterns like #[cfg(feature = "cloud_objects")] followed by more imports
    if line_idx >= 1:
        prev2 = lines[line_idx - 1].strip()
        if prev2 == GATE:
            return True
    return False

def has_already_gated_any(lines):
    """Check if the file already has any #[cfg(feature = "cloud_objects")] gating for cloud_object imports."""
    for i, line in enumerate(lines):
        if CLOUD_IMPORT_RE.match(line) and is_gated(lines, i):
            return True
    return False

def process_file(filepath):
    """Process a single file and add cfg gating to cloud_object imports.
    Returns (modified: bool, changes: list[str])."""
    try:
        with open(filepath, 'r') as f:
            content = f.read()
    except Exception as e:
        print(f"  ERROR reading {filepath}: {e}", file=sys.stderr)
        return False, []
    
    lines = content.splitlines(True)  # keep line endings
    edits = []  # (line_index, new_line_text)
    
    i = 0
    while i < len(lines):
        line = lines[i]
        m = CLOUD_IMPORT_RE.match(line)
        if m:
            if not is_gated(lines, i):
                edits.append((i, f"{GATE}\n{line}"))
                print(f"  {os.path.relpath(filepath, ROOT)}:{i+1}: adding gate")
        i += 1
    
    if not edits:
        return False, []
    
    # Apply edits in reverse order
    for line_idx, new_line in reversed(edits):
        lines[line_idx] = new_line
    
    new_content = ''.join(lines)
    if new_content != content:
        with open(filepath, 'w') as f:
            f.write(new_content)
    
    return True, [f"{os.path.relpath(filepath, ROOT)}:{e[0]+1}" for e in edits]

def main():
    # Read the grep results
    result = os.popen(
        'grep -rln "use crate::cloud_object::\\|use super::cloud_object::" app/src/ --include="*.rs" | grep -v "cloud_object/"'
    ).read()
    
    files = [f for f in result.strip().split('\n') if f.strip()]
    
    modified = []
    unchanged = []
    
    for filepath in files:
        filepath = filepath.strip()
        if not filepath:
            continue
        abs_path = os.path.join(ROOT, filepath) if not os.path.isabs(filepath) else filepath
        if os.path.exists(abs_path):
            changed, changes = process_file(abs_path)
            if changed:
                modified.append((filepath, changes))
            else:
                unchanged.append(filepath)
        else:
            print(f"  SKIP (not found): {filepath}", file=sys.stderr)
            unchanged.append(filepath)
    
    print(f"\n{'='*60}")
    print(f"Modified: {len(modified)} files")
    print(f"Already gated (unchanged): {len(unchanged)} files")
    
    if modified:
        print(f"\nModified files:")
        for fp, changes in modified:
            print(f"  {fp}:")
            for c in changes:
                print(f"    {c}")
    
    if unchanged:
        print(f"\nAlready gated (unchanged):")
        for fp in unchanged:
            print(f"  {fp}")

if __name__ == '__main__':
    main()
