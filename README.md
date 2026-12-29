<div align="center">

<img src="app/src-tauri/icons/128x128@2x.png" width="112" alt="">

# Pro File

**A file manager with the look of a Mac, for Linux, Windows and macOS.**<br>
It backs up your projects by your own rules and watches the health of your disks.

[![Release](https://img.shields.io/github/v/release/reza-hashemian/pro_file?label=release&color=2f7fe8)](https://github.com/reza-hashemian/pro_file/releases/latest)
![Systems](https://img.shields.io/badge/Linux%20%7C%20Windows%20%7C%20macOS-555)
![Made with Rust](https://img.shields.io/badge/made%20with-Rust%20%2B%20Tauri-b7410e)

**English** | [فارسی](README.fa.md)

[**Download**](https://github.com/reza-hashemian/pro_file/releases/latest)

<img src="docs/en/home.webp" width="860" alt="The home folder in Pro File, with colour tags, disks and a server in the sidebar">

</div>

## Why another file manager?

Copying a folder full of projects is slow and wasteful: gigabytes of `node_modules`, `target` and `venv` that any tool can build again, links that run in circles, and names that Windows refuses. Pro File knows the difference between your work and what can be rebuilt. It shows what it is going to copy, what it leaves out and why, and only then starts.

## Backups by your own rules

<img src="docs/en/backup.webp" width="860" alt="A backup plan that lists what is left out, with the reason for each folder">

- **You see the plan first.** Every folder that is left out comes with its reason.
- **It understands projects.** `.gitignore` is respected, and Node, Rust and Python build folders are recognised.
- **Nothing unique gets lost silently.** If an ignore file hides something no tool can rebuild, such as a local database, it asks first.
- **Only changes are copied.** Moved and renamed files are moved in the backup too, not copied again.
- **Old versions stay for a while.** What you delete goes to an archive for 30 days.
- **Secrets can be encrypted.** `.env` files and keys are stored in the open [age](https://age-encryption.org) format.
- **It can be checked.** One click compares the whole backup with its recorded hashes.

- **Rules are set step by step.** Tick what you do not need, such as logs or `.venv`, and every page explains itself. The rules stay a plain text file.
- **Lists run when a disk is connected.** Back up many folders to a disk, or a whole work disk to your computer. A folder with rules of its own keeps them; the others use the rules of the list. The app has to be open for this.

Want to write the rules yourself? **[Writing backup rules](docs/rules.md)** explains them with examples.

## Two panes, tabs and colour tags

<img src="docs/en/panes.webp" width="860" alt="Two folders side by side in the dark theme, with Git marks on projects">

- Icons, list and columns, with a quick preview on the space bar
- Two folders side by side with `F3`; copy across with `F6`
- Colour tags that stay on a file when it is renamed or moved, and tags of your own in any colour
- Covers for films and PDFs, once you turn them on (Linux needs `ffmpeg` and `poppler-utils`)
- New files from the right-click menu: text, Markdown, scripts, or your own templates
- Copy, paste and drag files to and from other programs, such as chats, browsers and editors
- Undo for copying, moving, renaming and the trash
- Backup, Git and the other tools open beside the files and keep their results while you browse
- **Open with** any program from the right-click menu, once or always
- Extract zip, rar, 7z and tar archives, also with a password, without installing anything
- SMB and SFTP servers in the sidebar
- A glass look, if you like it, as strong as you like it
- Light and dark, English and Persian, with full right-to-left layout

## Share files on your network

Right-click a file or folder and choose **Share on the network**. A phone scans the code, any other device opens the address in its browser. Nothing has to be installed there.

- Whole folders can be taken as one file, and films play right in the browser
- Let others send files into the folder too, if you allow it. They never replace a file
- See who opened, took or sent something, and stop at any time

The address cannot be guessed and only works inside your own network. Hidden files stay out. The files are sent without encryption, so share only on networks you trust. If the address does not open, allow port 4870 in your firewall.

## Git beside your files

<img src="docs/en/git.webp" width="860" alt="The history of a project with its branches drawn as lines, and commits that are not pushed marked">

- Projects and files show what is changed and what is not pushed yet
- Read the changes, pick files, commit, push and pull
- The history as a graph, with every commit's files
- Create, switch, merge and delete branches
- A change you discard is set aside and can be brought back

It runs the Git on your computer, with your own settings and keys. If a project's settings name programs that Git would run, it asks before it touches them.

## Docker beside your files

In a folder with a Compose file, the status bar shows how many of its containers are running. The Docker page has the rest:

- Up, build, restart, pull and down, with the output as it comes
- State, health, processor and memory of every container
- Live logs of one service or all of them, with a filter
- A terminal inside a container, or a single command without leaving the page
- Networks drawn with their services, and which ports other computers can reach
- Volumes with their size and who uses them. Back one up to a `.tar.gz`, put it back, or delete it. Containers can rest during the copy, and before data is replaced the present data is kept beside the backup
- Processes and environment variables; values stay hidden until you ask
- Several Compose files in one folder or below it, alone or together with the general one
- All other Docker projects on the computer

It runs the Docker on your computer. Deleting volumes is a separate button that names them first.

## See what fills the disk

<img src="docs/en/space.webp" width="860" alt="A map of a folder in which every box is as large as its size">

The map shows where the space went. Two more tools help to get it back: one finds build folders of old projects, the other finds duplicate files by their content. Neither removes anything without asking.

## Disk health and repair

<img src="docs/en/health.webp" width="860" alt="The health page of a disk with findings in plain words">

Hardware warnings in plain words, a surface scan, rescue of files from a failing disk, and repair. The exact command is always shown before a repair, and repair stays locked while a failing disk still holds files that should be rescued first. *Linux and Windows for now; the Windows part is new.*

## Everything from the keyboard

<img src="docs/en/palette.webp" width="860" alt="The command palette finds commands and folders by name">

| Keys | |
|---|---|
| `Ctrl+K` | Command palette: any folder or command by its name |
| `Space`, `Ctrl+I` | Quick preview, details |
| `F3`, `Tab` | Two panes, go to the other one |
| `F6`, `Shift+F6` | Copy or move to the other pane |
| `Ctrl+1`, `Ctrl+2`, `Ctrl+3` | Icons, list, columns |
| `Ctrl+T`, `Ctrl+W`, `Ctrl+Tab` | New tab, close tab, next tab |
| `Ctrl+F`, `Ctrl+L`, `Ctrl+H` | Search, type a path, hidden files |
| `F2`, `Delete`, `Ctrl+Z` | Rename, trash, undo |

On a Mac, use `⌘` in place of `Ctrl`.

## Install

Get the file for your system from the [latest release](https://github.com/reza-hashemian/pro_file/releases/latest):

| System | File |
|---|---|
| Windows | `-setup.exe` or `.msi` |
| macOS (Intel and Apple) | `.dmg` |
| Debian, Ubuntu | `.deb` |
| Fedora, openSUSE | `.rpm` |
| Other Linux | `.AppImage` |

The app is not signed, so Windows and macOS warn the first time. On Windows choose *More info*, then *Run anyway*. On macOS open *System Settings*, *Privacy & Security*, *Open Anyway*. The macOS file sometimes arrives a little later than the others.

### What works where

| | Linux | Windows | macOS |
|---|---|---|---|
| Files, tabs, two panes, tags | yes | yes | yes |
| Backups | yes | yes | yes |
| SMB servers | yes, with GVfs | yes | opens in Finder |
| SFTP servers | yes, with GVfs | not yet | not yet |
| Disk health and repair | yes | yes, new | not yet |
| Git page | yes, needs Git | yes, needs Git | yes, needs Git |
| Docker page | yes, needs Docker Compose | yes, untested | yes, untested |
| Open with another program | yes | yes, untested | yes, untested |
| Extracting archives | yes | yes, window untested | yes, window untested |
| Default file manager | yes | yes, untested | not possible |
| Sharing on the network | yes | yes, untested | yes, untested |
| Glass look | blurred wallpaper, or clear | real blur, untested | real blur, untested |

> [!NOTE]
> This is an early version, tested mostly on Linux. Try it on files you have a copy of.

### As the default file manager

Open the menu with the sliders and turn on **Default file manager**. Folders then open in Pro File, and so does *Show in folder* in browsers and chats, with the file chosen and in view. If your earlier file manager is still running, it goes on answering until it ends. Turning it off brings the earlier default back. The window in which a browser lets you choose a file to upload belongs to your desktop and stays as it is.

The app goes online only when you ask it to: for servers, Git, and *Check for updates* on the page *About Pro File*, which can also check once a day.

Known limits: on Windows and macOS, files that were cut arrive in other programs as a copy, videos open in their own app rather than in the preview, and on macOS things are put back from the trash in Finder.

## Backups in the terminal

`pro-file-cli` uses the same rules as the window.

```sh
pro-file-cli sample > rules.toml             # a commented example; set source and destination
pro-file-cli init rules.toml                 # once, prepares the destination
pro-file-cli plan rules.toml                 # only shows what would happen
pro-file-cli sync rules.toml                 # shows the plan, asks, then runs
pro-file-cli explain rules.toml app/.env     # which rule decides about this file
pro-file-cli encrypt rules.toml              # sets a password for .env files and keys
pro-file-cli verify  /path/to/backup         # compares the whole backup with its hashes
pro-file-cli restore /path/to/backup new-dir # rebuilds the folder in an empty place
```

Exit codes: `0` complete, `1` stopped, `2` finished, but some files need a look.

> [!WARNING]
> If you lose the password of an encrypted backup, nothing can open those files. Keep the folder `.backup-state` as well: the key is inside. Names, sizes and dates are not hidden.

Encrypted files should also open without Pro File, using age 1.3 or newer:

```sh
age -d -i /path/to/backup/.backup-state/key.age /path/to/backup/app/.env
```

## Build it yourself

You need a current stable [Rust](https://rustup.rs) and the [system libraries of Tauri](https://tauri.app/start/prerequisites/).

```sh
cargo build --release -p pro-file-app --features tauri/custom-protocol   # target/release/pro-file
cargo build --release -p pro-file-cli                                    # target/release/pro-file-cli
```

All logic is in Rust; the window is plain JavaScript without a framework.

| Folder | |
|---|---|
| `crates/rules` | Which file is copied and why |
| `crates/sync` | Backup, restore, encryption |
| `crates/files` | Everything the window does with files |
| `crates/disk` | Health, scan, rescue, repair |
| `crates/cli` | The terminal program |
| `app` | The window |

### Tests

```sh
cargo test

# The window, with real mouse and keyboard events in headless Chrome (needs node 22, ImageMagick and ffmpeg;
# the Docker checks run only where Docker and a small image are present)
cargo build -p pro-file-files --example bridge
node app/tests/ui.mjs target/debug/examples/bridge /an/empty/folder
```

### Code of others

RAR archives are read with UnRAR by Alexander Roshal, under its own terms:

> UnRAR source code may be used in any software to handle RAR archives without limitations free of charge, but cannot be used to develop RAR (WinRAR) compatible archiver and to re-create RAR compression algorithm, which is proprietary. Distribution of modified UnRAR source code in separate form or as a part of other software is permitted, provided that full text of this paragraph, starting from "UnRAR source code" words, is included in license, or in documentation if license is not available, and in source code comments of resulting package.

Found a bug or missing something? [Open an issue](https://github.com/reza-hashemian/pro_file/issues).
