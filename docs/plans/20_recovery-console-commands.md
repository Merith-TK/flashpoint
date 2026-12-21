# Plan 20: Recovery Console Commands + FAT32 Path Fix

## Overview

Add `mv`, `cp`, `edit`, `lua exec`, `mkdir`, `rmdir`, `rm`, `touch` to the recovery UART console and CLI. Fix FAT32 subdirectory path handling so all file operations work across directories.

## Status: SHIPPED — console commands (list/mv/cp/mkdir/rmdir/rm/touch/edit/lua/info) verified on CYD hardware 2026-12-20; FAT32 subdirectory operations included

## Problem

embedded-sdmmc's `ShortFileName` rejects `/` (0x2F). Every `VolumeManager` method takes `N: ToShortFileName`, so `open_file_in_dir`, `find_directory_entry`, `delete_file_in_dir`, `make_dir_in_dir` all fail on paths containing `/`. This means:

- `mv luatest.lua TEST/selftest.lua` hangs (copy can't open source/dest in subdirs)
- `rm test.md` may fail silently (SFN lookup issues)
- `cp` to subdirectories fails
- `mkdir` at root works but `mkdir TEST/sub` fails

Only `list_dir` handles subdirs, and only one level deep via `open_dir`.

## Root Cause

FAT32 backend passes raw path strings to embedded-sdmmc methods that expect single-component filenames.

## Fix: Path Traversal Helper + True Rename

### Step 1: `resolve_parent()` helper in `fat.rs`

Splits a path like `"TEST/subdir/file.txt"` into intermediate directories + leaf:

```rust
fn resolve_parent(&mut self, path: &str) -> Result<(RawDirectory, String), FsError>
```

- Split path on `/`, skip empty components
- Start from `self.raw_root`
- For each intermediate component, call `mgr.open_dir(current, component)`
- Return (final_parent_dir, leaf_name)
- Caller closes intermediate dirs when done

### Step 2: Update all FAT32 methods

Every method that takes a path calls `resolve_parent(path)` to get `(parent_dir, leaf)`, then operates against that parent. Methods:

- `open(name)` → resolve, open file in parent
- `exists(name)` → resolve, find entry in parent
- `write_file(name, data)` → resolve, create/truncate in parent
- `append_file(name, data)` → resolve, append in parent
- `remove_file(name)` → resolve, delete in parent
- `mkdir(name)` → resolve, make dir in parent
- `list_dir(path)` → resolve intermediate dirs, iterate final dir
- `copy(src, dst)` → resolve both, read from src parent, write to dst parent
- `copy_recursive(src, dst)` → resolve, recurse with constructed child paths

### Step 3: True FAT32 rename via raw block device

Instead of copy+delete:

1. `resolve_parent(old)` → `(parent_dir, old_leaf)`
2. `find_directory_entry(parent_dir, old_leaf)` → `DirEntry` with `entry_block`, `entry_offset`
3. Convert `new_leaf` to `ShortFileName`
4. Check `find_directory_entry(parent_dir, new_leaf)` doesn't exist
5. Modify `dir_entry.name = new_sfn`
6. Read block at `entry_block` via `device()`
7. Serialize modified entry into 32 bytes at `entry_offset`
8. Write block back
9. Handle LFN entries if name > 8.3 chars

### Step 4: Fix exFAT rename

Check if exfat-slim has native rename. If not, keep copy+delete (it works for exFAT since paths are handled natively).

## Console Commands (already implemented, pending path fix)

| Command | Description |
|---------|-------------|
| `mv <src> <dst>` | Rename/move (true rename on FAT32) |
| `cp <src> <dst>` | Copy file/dir recursively |
| `mkdir <dir>` | Create directory |
| `rmdir <dir>` / `rd` | Remove empty directory |
| `rm <file>` / `del` | Remove file |
| `touch <file>` | Create empty file |
| `edit <file>` | Bare-bones terminal editor |
| `lua exec <file>` | Execute Lua file from SD |

## CLI Subcommands (already implemented)

| Command | Description |
|---------|-------------|
| `flashpoint mv <src> <dst>` | Rename on device |
| `flashpoint cp <src> <dst>` | Copy on device |
| `flashpoint edit <file>` | Pull → $EDITOR → push |
| `flashpoint exec <file>` | Execute Lua on device |

## Lua API (already implemented)

| Function | Description |
|----------|-------------|
| `fs.rename(old, new)` | Rename/move |
| `fs.copy(src, dst)` | Recursive copy |
| `fs.mv(old, new)` | Alias for rename |

## Files Affected

| File | Changes |
|------|---------|
| `firmware/src/fs/fat.rs` | `resolve_parent()`, true `rename()`, update all methods |
| `firmware/src/fs/exfat.rs` | Possibly fix rename (check exfat-slim API) |
| `firmware/src/runtime/protocol/mod.rs` | Already has handlers + console commands |
| `flashpoint-cli/src/main.rs` | Already has CLI subcommands |

## Verification

- `mkdir TEST` → `ls` shows `TEST/`
- `touch TEST/hello.txt` → `ls TEST/` shows `hello.txt`
- `mv README.md TEST/renamed.md` → instant, `ls TEST/` shows `renamed.md`
- `rm TEST/renamed.md` → file removed
- `cp luatest.lua TEST/copy.lua` → file copied
- `rmdir TEST` → directory removed (after emptying)
- `edit TEST/hello.txt` → editor works on subdir files
