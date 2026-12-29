# Writing backup rules

[فارسی](rules.fa.md) | [Back to the README](../README.md)

You do not have to write anything to get a backup: right-click a folder, choose **Back up this folder**, and Pro File makes a rules file with good defaults. This page is for when you want to change it.

- [Where the rules are](#where-the-rules-are)
- [The shortest file that works](#the-shortest-file-that-works)
- [Who decides first](#who-decides-first)
- [How patterns work](#how-patterns-work)
- [Leaving things out](#leaving-things-out)
- [Keeping things anyway](#keeping-things-anyway)
- [How files are compared](#how-files-are-compared)
- [Old versions and deleted files](#old-versions-and-deleted-files)
- [Encrypting secrets](#encrypting-secrets)
- [Links and disks](#links-and-disks)
- [Recipes](#recipes)
- [When something is not as expected](#when-something-is-not-as-expected)

## Where the rules are

Every backup has one text file in [TOML](https://toml.io). In the window: menu, **Backup**, then **Rules** under the backup. They are shown as five pages: places, what is copied, how files are compared, old versions, and a page to try the rules on any file. Each tick changes one line of the file, and your comments stay. **See the rules as text** shows the file itself, where everything on this page can be written.

A **backup list** has general rules of the same kind. They count for every folder in the list that has no backup of its own.

You can also bring a file of your own with **Choose a rules file**. The files are kept here, and the terminal program `pro-file-cli` reads the same ones:

| System | Folder |
|---|---|
| Linux | `~/.config/pro-file/backups` |
| Windows | `%APPDATA%\pro-file\backups` |
| macOS | `~/Library/Application Support/pro-file/backups` |

A mistake never passes silently. A misspelled word such as `gitingore` stops the backup and is named.

## The shortest file that works

```toml
name = "work"
source = "/home/me/work"

[destination]
path = "/media/me/BackUp/work"
```

Everything you leave out has a default. On Windows, write paths with `/` or in single quotes: `"C:/Users/me/work"` or `'C:\Users\me\work'`.

## Who decides first

For every file, the first line that fits wins:

1. **Build folders** are left out as a whole (`rebuildable`). Nothing inside them can be kept, not even with `always_keep`.
2. **`always_keep`** copies the file, whatever comes below.
3. **`not_needed`** leaves it out.
4. **Your own ignore files** (`.backupignore`), then **`.gitignore`**.
5. A **`[[compare]]`** group with `by = "skip"` leaves it out.
6. **Virtual machine images** are asked about (`vm_images`).
7. Everything else is copied.

When a whole disk is backed up, the folders of the operating system in its top folder, such as `$RECYCLE.BIN`, `System Volume Information` and `lost+found`, are always left out.

## How patterns work

These rules are for the lists in the rules file: `always_keep`, `not_needed`, `match`.

| Pattern | Fits |
|---|---|
| `*.db` | Files with this ending, in any folder |
| `notes.txt` | Files with exactly this name, in any folder |
| `/big.iso` | Only the one directly in the source folder |
| `app/data/**` | Everything in `app/data`, at any depth |
| `app/*/cache.bin` | One folder in between; `*` never crosses a `/` |
| `**/raw/*.mov` | `raw` at any depth |
| `*.{pdf,bak}` | Either ending |

- A pattern **without** `/` looks at the name only. **With** `/` it looks at the whole path, starting from the source folder.
- Patterns fit **files**, not folders. For a folder write `folder/**`.
- Capital and small letters are the same.
- `[` has a meaning of its own. For a folder named `[01]-notes`, write `[[]01]-notes/**`.

`.gitignore` and `.backupignore` use the usual [gitignore format](https://git-scm.com/docs/gitignore), where `folder/` does fit a folder.

## Leaving things out

**With a `.backupignore` file**, put into any folder. It works like `.gitignore`, only for backups, so Git does not notice it:

```gitignore
# .backupignore
*.tmp
logs/
```

**With `not_needed`** in the rules file:

```toml
[ignore]
not_needed = ["*.iso", "videos/raw/**"]
```

**Build folders** are recognised by what is around them, not by name. A folder you happened to call `target` stays, unless there is a `Cargo.toml` beside it.

| Name in `rebuildable` | What it means |
|---|---|
| `node` | `node_modules` beside a `package.json` |
| `next` | `.next` beside a `package.json` |
| `rust` | `target` beside a `Cargo.toml` |
| `python-venv` | A folder with `pyvenv.cfg` in it |
| `pycache` | `__pycache__` |
| `cachedir` | A folder that a program marked as a cache |

To copy one of them after all, leave it out of the list:

```toml
[ignore]
rebuildable = ["python-venv", "rust", "pycache", "cachedir"]   # node_modules is copied
```

To ignore `.gitignore` files completely: `gitignore = false`.

## Keeping things anyway

`.gitignore` often names things you do want in a backup, such as a local database or `.env`. There are two ways:

```toml
[ignore]
always_keep = [".env*", "*.sqlite", "app/data/**"]
```

or in a `.backupignore`, which wins over `.gitignore`:

```gitignore
!app/dist/
```

Without either, Pro File does not lose them silently: the plan asks **Should these be in the backup too?** and writes your answer into the rules.

> If you write `always_keep` yourself, it replaces the default list. Keep `".env*"` and `"*.sqlite"` in it if you want them.

## How files are compared

Only changed files are copied. `by` says how a change is found. The **first group** that fits counts; all other files use `size+mtime`.

| `by` | Reads | Good for |
|---|---|---|
| `hash` | The whole file | Code and documents |
| `sample` | Start, middle and end | Large files that change |
| `size+mtime` | Nothing, only size and date | Everything else |
| `size` | Nothing, only the size | Films and music |
| `skip` | | Leaves the file out |

```toml
[[compare]]
match = ["*.rs", "*.md"]
by    = "hash"

[[compare]]
match = ["*.mp4", "*.mkv"]
by    = "size"
```

`sample` and `size` can miss a change. **Compare all content** in the plan, or `--full` in the terminal, reads everything once.

> As long as you write no group, code and text use `hash`, and films and music use `size`. The first `[[compare]]` you write replaces all of these defaults.

## Old versions and deleted files

```toml
[safety]
replaced      = "versions"   # or "overwrite"
gone_from_src = "archive"    # or "leave", "delete"
keep_days     = 30           # 0 keeps them forever
stall_seconds = 20           # gives up on a file when nothing moved for this long
```

- `replaced`: a file that changed. `versions` keeps the older one, `overwrite` does not.
- `gone_from_src`: a file you deleted. `archive` puts its copy away for `keep_days`, `leave` lets it stay, `delete` removes it at once.

Both are kept in the folder `.backup-state` of the backup, under `versions` and `archive`, with the date and the same paths as before. If more than half of the files are gone at once, the backup does not run until you agree, since that is often a disk that is not connected.

## Encrypting secrets

Do not write this part by hand. Choose **Encryption** under the backup, or run `pro-file-cli encrypt rules.toml`. It asks for a password and adds:

```toml
[encrypt]
match = [".env*", "*.pem", "*.key", "id_rsa", "id_ed25519"]
key   = "..."
```

Afterwards you may change `match`, but not `key`. A backup never needs the password, only restoring does. **If you lose the password, nothing can open those files.** Names, sizes and dates stay visible.

## Links and disks

```toml
[links]
supported   = "keep"     # or "record", "skip"
unsupported = "record"   # or "skip"
```

A link is never followed, so links that run in circles do no harm. `record` only writes the link down, and restoring creates it again. `unsupported` is for destinations that cannot hold links, such as an exFAT disk.

On Linux a disk can be named by its id, so the backup finds it wherever it is mounted. `lsblk -o NAME,LABEL,UUID` shows the ids. `path` is then a path inside that disk:

```toml
[destination]
disk = "uuid:1234-ABCD"
path = "backup/work"
```

## Recipes

**Projects, with local databases and secrets**

```toml
name = "projects"
source = "/home/me/projects"

[destination]
path = "/media/me/BackUp/projects"

[ignore]
always_keep = [".env*", "*.sqlite", "*.db"]
not_needed  = ["*.log", "*.iso"]
```

**Photos and films: nothing thrown away, quick to compare**

```toml
name = "media"
source = "/home/me/Pictures"

[destination]
path = "/media/me/BackUp/pictures"

[ignore]
gitignore   = false
rebuildable = []

[[compare]]
match = ["*.jpg", "*.raw", "*.mp4", "*.mov"]
by    = "size+mtime"

[safety]
gone_from_src = "leave"   # what is deleted here stays in the backup
```

**An exact copy without history**

```toml
name = "mirror"
source = "/home/me/work"

[destination]
path = "/media/me/BackUp/work"

[ignore]
gitignore   = false
rebuildable = []
vm_images   = "copy"

[safety]
replaced      = "overwrite"
gone_from_src = "delete"
```

> With the last one, a file deleted by accident is also gone from the backup after the next run.

## When something is not as expected

Ask which rule decides:

```console
$ pro-file-cli explain rules.toml app/other.db
left out: "*.db" in .gitignore

$ pro-file-cli explain rules.toml shop/node_modules/x/i.js
left out: can be rebuilt (Node)
```

In the window it is **Rules**, then **Try the rules on a file**. The plan also lists everything that is left out, with the reason, before anything is copied.

| You see | Likely reason |
|---|---|
| `not_needed = ["folder"]` does nothing | Patterns fit files. Write `folder/**` |
| `always_keep` does nothing in `node_modules` | Build folders come first. Take `node` out of `rebuildable` |
| `!file` in `.backupignore` does nothing | Its folder is ignored. Bring the folder back first: `!folder/` |
| A rule for `[name]` does nothing | Write the bracket as `[[]` |
| "is not set up as a backup destination" | Is the right disk connected? If so, choose **Set up destination** once, or run `init` |
