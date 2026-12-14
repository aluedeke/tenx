# Changelog

All notable changes to this project are documented here. Sections are generated
from commit messages by [git-cliff](https://git-cliff.org) when a release is cut
(`scripts/release.sh`, see `cliff.toml`); nothing here is written by hand.
Versions follow [Semantic Versioning](https://semver.org).

## [0.53.0] - 2026-12-14

### Added

- **mcp:** Add tenx_get_transcript, a task's last exchanges (#92)

### Fixed

- **sessions:** Keep only an agent pane on tenx's own server (#90)

[0.53.0]: https://github.com/aluedeke/tenx/compare/v0.52.1...v0.53.0

## [0.52.1] - 2026-12-11

### Fixed

- **tmux:** Keep a foreign TMUX_PANE out of tenx and its tests (#88)
- **web:** Start the tenx web service on an SSH login after a restart (#89)

[0.52.1]: https://github.com/aluedeke/tenx/compare/v0.52.0...v0.52.1

## [0.52.0] - 2026-12-10

### Added

- **task:** Add tenx task cleanup to delete finished tasks safely (#87)

[0.52.0]: https://github.com/aluedeke/tenx/compare/v0.51.3...v0.52.0

## [0.51.3] - 2026-12-04

### Fixed

- **web:** Keep the tenx web service running when the screen session ends (#85)

[0.51.3]: https://github.com/aluedeke/tenx/compare/v0.51.2...v0.51.3

## [0.51.2] - 2026-12-03

### Fixed

- **web:** Stop the terminal flickering at the bottom of a task window (#86)

[0.51.2]: https://github.com/aluedeke/tenx/compare/v0.51.1...v0.51.2

## [0.51.1] - 2026-12-02

### Fixed

- **push:** Log refused iOS devices, retry the other APNs environment (#80)

[0.51.1]: https://github.com/aluedeke/tenx/compare/v0.51.0...v0.51.1

## [0.51.0] - 2026-12-02

### Added

- **web:** Reload an open page when tenx web runs a new build (#81)
- **schedule:** Approve schedules in tenx web, run only what was approved (#83)

### Fixed

- **web:** Stop typed keys waiting up to a second on a process check (#84)

[0.51.0]: https://github.com/aluedeke/tenx/compare/v0.50.0...v0.51.0

## [0.50.0] - 2026-11-27

### Added

- **web:** Drop the localhost page tunnel, open addresses as given (#75) (breaking)
- **web:** Open links in their installed app first, else as a page (#76)
- **web:** Edit a page's address, open a held link as a page (#77)

[0.50.0]: https://github.com/aluedeke/tenx/compare/v0.49.0...v0.50.0

## [0.49.0] - 2026-11-27

### Added

- **web:** Hear the microphone with a speech server that knows German (#70)
- **task:** Name task branches with a per-workspace `branch` pattern (#74)

[0.49.0]: https://github.com/aluedeke/tenx/compare/v0.48.0...v0.49.0

## [0.48.0] - 2026-11-27

### Added

- **web:** Reach a page's localhost through tenx web's address (#73) (breaking)

[0.48.0]: https://github.com/aluedeke/tenx/compare/v0.47.0...v0.48.0

## [0.47.0] - 2026-11-27

### Added

- **web:** Show a page's browser bar in the tab bar's larger size (#72)

[0.47.0]: https://github.com/aluedeke/tenx/compare/v0.46.1...v0.47.0

## [0.46.1] - 2026-11-27

### Fixed

- **task:** Stop Claude asking to trust each repo folder at every start (#71)

[0.46.1]: https://github.com/aluedeke/tenx/compare/v0.46.0...v0.46.1

## [0.46.0] - 2026-11-27

### Added

- **web:** Open a task's localhost dev server as a page on the phone (#69)

[0.46.0]: https://github.com/aluedeke/tenx/compare/v0.45.0...v0.46.0

## [0.45.0] - 2026-11-26

### Added

- **web:** Draw a tabbed window's tabs as a bar over tmux's strip (#66)
- **web:** Keep web pages as tabs of a task, with workspace logins (#68)

[0.45.0]: https://github.com/aluedeke/tenx/compare/v0.44.0...v0.45.0

## [0.44.0] - 2026-11-25

### Added

- **web:** Create a task in the background, the list stays usable (#64)

[0.44.0]: https://github.com/aluedeke/tenx/compare/v0.43.0...v0.44.0

## [0.43.0] - 2026-11-24

### Added

- **web:** Right-click a link in the terminal to copy, open or share it (#63)

[0.43.0]: https://github.com/aluedeke/tenx/compare/v0.42.0...v0.43.0

## [0.42.0] - 2026-11-24

### Added

- Hold a link in the terminal to copy, open or share it (#62)

[0.42.0]: https://github.com/aluedeke/tenx/compare/v0.41.0...v0.42.0

## [0.41.0] - 2026-11-20

### Added

- **notify:** Let agents notify you on your devices with tenx notify (#61)

[0.41.0]: https://github.com/aluedeke/tenx/compare/v0.40.0...v0.41.0

## [0.40.0] - 2026-11-17

### Added

- **secrets:** Keep a typed secret for the whole workspace (#60)

[0.40.0]: https://github.com/aluedeke/tenx/compare/v0.39.0...v0.40.0

## [0.39.0] - 2026-11-14

### Added

- **mcp:** List each task's Claude Code agent and each agent's scope (#59)

[0.39.0]: https://github.com/aluedeke/tenx/compare/v0.38.0...v0.39.0

## [0.38.0] - 2026-11-13

### Added

- **links:** Open Obsidian links and list them in the sidebar (#58)

[0.38.0]: https://github.com/aluedeke/tenx/compare/v0.37.2...v0.38.0

## [0.37.2] - 2026-11-13

### Fixed

- **status:** Show a task as done after you stop its turn with Esc (#57)

[0.37.2]: https://github.com/aluedeke/tenx/compare/v0.37.1...v0.37.2

## [0.37.1] - 2026-11-13

### Fixed

- **task:** Read quoted Claude agent descriptions as YAML does (#56)

[0.37.1]: https://github.com/aluedeke/tenx/compare/v0.37.0...v0.37.1

## [0.37.0] - 2026-11-13

### Added

- **service:** Run dev servers with `tenx service`, ending the turn (#53)
- **task:** Start a task's Claude session as a Claude Code agent (#54)

### Fixed

- **status:** Keep a task working while its monitor waits as you chat (#55)

[0.37.0]: https://github.com/aluedeke/tenx/compare/v0.36.1...v0.37.0

## [0.36.1] - 2026-11-12

### Fixed

- **web:** Paste a secret value with a real Paste button (#51)

[0.36.1]: https://github.com/aluedeke/tenx/compare/v0.36.0...v0.36.1

## [0.36.0] - 2026-11-12

### Added

- **ios:** Reload the page from the iPad's Window menu (⌘R)

### Fixed

- **ios:** Keep the iPad window buttons free of the page's header

[0.36.0]: https://github.com/aluedeke/tenx/compare/v0.35.0...v0.36.0

## [0.35.0] - 2026-11-12

### Added

- **secrets:** Take new secret values from the clipboard (#50)

### Fixed

- **init:** Leave AGENTS.md to the user (#49)

[0.35.0]: https://github.com/aluedeke/tenx/compare/v0.34.0...v0.35.0

## [0.34.0] - 2026-11-11

### Added

- **task:** Merge --description into --prompt (#48) (breaking)

[0.34.0]: https://github.com/aluedeke/tenx/compare/v0.33.0...v0.34.0

## [0.33.0] - 2026-11-10

### Added

- **web:** Keep macOS permissions across upgrades with a signed app

[0.33.0]: https://github.com/aluedeke/tenx/compare/v0.32.0...v0.33.0

## [0.32.0] - 2026-11-10

### Added

- **web:** Carry images between a device's clipboard and the Mac's

### Fixed

- **web:** List the other tasks when one workspace's folder won't open
- **ios:** Sync a WebP image copied in Safari, not its address

[0.32.0]: https://github.com/aluedeke/tenx/compare/v0.31.0...v0.32.0

## [0.31.0] - 2026-11-09

### Added

- **web:** Drag the task list's edge to set its width
- **sidebar:** Name Linear issues from their links

[0.31.0]: https://github.com/aluedeke/tenx/compare/v0.30.0...v0.31.0

## [0.30.0] - 2026-11-09

### Added

- **web:** Drag the sidebar's edge to set its width

[0.30.0]: https://github.com/aluedeke/tenx/compare/v0.29.0...v0.30.0

## [0.29.0] - 2026-11-09

### Added

- **web:** Paste and settings through the tenx iOS app
- **ios:** Native iPhone and iPad app around tenx web
- **ios:** Purple dot in the app icon, like the wordmark's x
- Purple dot in the tenx mark, like the wordmark's x
- **ios:** Sync the clipboard with the Mac, no key bar on a keyboard

[0.29.0]: https://github.com/aluedeke/tenx/compare/v0.28.0...v0.29.0

## [0.28.0] - 2026-11-08

### Added

- **column:** Drop the PR chips from the task list
- **column:** Drop the link chips and the `f` key from the task list (breaking)

[0.28.0]: https://github.com/aluedeke/tenx/compare/v0.27.0...v0.28.0

## [0.27.0] - 2026-11-08

### Added

- **sidebar:** Show a task's links with their state, git and todos
- **sidebar:** Show every linked PR's checks and comments

### Fixed

- **sidebar:** Stop blocking agent commits and show the right PRs

[0.27.0]: https://github.com/aluedeke/tenx/compare/v0.26.0...v0.27.0

## [0.26.0] - 2026-11-08

### Added

- **schedule:** Add the rules that decide when a scheduled task runs
- **schedule:** Run prompts on a timetable with tenx schedule
- Swap the Homebrew release for a test build of a checkout, and back

### Documentation

- Describe scheduled tasks in the README and the tenx skill

[0.26.0]: https://github.com/aluedeke/tenx/compare/v0.25.1...v0.26.0

## [0.25.1] - 2026-11-06

### Fixed

- **tmux:** Set the tab strip apart on a bar of its own colour

[0.25.1]: https://github.com/aluedeke/tenx/compare/v0.25.0...v0.25.1

## [0.25.0] - 2026-11-06

### Added

- **tmux:** Open task windows with tabs: the agent, a shell and nvim
- **column:** Open the new-task form with Ctrl+n from the task screen

### Fixed

- **task:** Find a task created with `--ws-dir .` in the task list

[0.25.0]: https://github.com/aluedeke/tenx/compare/v0.24.3...v0.25.0

## [0.24.3] - 2026-11-06

### Fixed

- **web:** Hide the install hint and notification switch in the iOS app (#31)

[0.24.3]: https://github.com/aluedeke/tenx/compare/v0.24.2...v0.24.3

## [0.24.2] - 2026-11-06

### Fixed

- **column:** Draw a task that waits on a script as an hourglass (#29)

[0.24.2]: https://github.com/aluedeke/tenx/compare/v0.24.1...v0.24.2

## [0.24.1] - 2026-11-06

### Fixed

- **status:** End a task's working state when its script is gone (#28)

[0.24.1]: https://github.com/aluedeke/tenx/compare/v0.24.0...v0.24.1

## [0.24.0] - 2026-11-05

### Added

- **web:** Find an MCP tool's task by its title, send without waiting

[0.24.0]: https://github.com/aluedeke/tenx/compare/v0.23.2...v0.24.0

## [0.23.2] - 2026-11-04

### Fixed

- **web:** Show the new-task form on a phone
- **web:** Show only the agent's pane on a phone

[0.23.2]: https://github.com/aluedeke/tenx/compare/v0.23.1...v0.23.2

## [0.23.1] - 2026-11-04

### Fixed

- **status:** Show a session as working while its background script runs (#26)

[0.23.1]: https://github.com/aluedeke/tenx/compare/v0.23.0...v0.23.1

## [0.23.0] - 2026-11-04

### Added

- **web:** Push task events to MCP clients (#25)

[0.23.0]: https://github.com/aluedeke/tenx/compare/v0.22.4...v0.23.0

## [0.22.4] - 2026-11-03

### Fixed

- **web:** Draw Claude's ⏺ as a text symbol on iPad and iPhone (#22)

[0.22.4]: https://github.com/aluedeke/tenx/compare/v0.22.3...v0.22.4

## [0.22.3] - 2026-11-03

### Fixed

- **web:** Draw the newest emojis (🫠, 🪿) at full width (#20)

[0.22.3]: https://github.com/aluedeke/tenx/compare/v0.22.2...v0.22.3

## [0.22.2] - 2026-11-03

### Fixed

- **web:** Draw emojis like ⚠️, 👍🏽 and flags at full width (#19)

[0.22.2]: https://github.com/aluedeke/tenx/compare/v0.22.1...v0.22.2

## [0.22.1] - 2026-11-03

### Fixed

- **web:** Draw emojis at full width in the terminal

[0.22.1]: https://github.com/aluedeke/tenx/compare/v0.22.0...v0.22.1

## [0.22.0] - 2026-11-03

### Added

- **mcp:** Show a task in the page the voice assistant talks from

[0.22.0]: https://github.com/aluedeke/tenx/compare/v0.21.1...v0.22.0

## [0.21.1] - 2026-11-03

### Fixed

- **web:** Pin a task from the row menu so sweep never closes its window

[0.21.1]: https://github.com/aluedeke/tenx/compare/v0.21.0...v0.21.1

## [0.21.0] - 2026-11-03

### Added

- **web:** Open a text field to paste into when the clipboard is refused
- **secrets:** Answer secrets requests in a web form in tenx web

[0.21.0]: https://github.com/aluedeke/tenx/compare/v0.20.1...v0.21.0

## [0.20.1] - 2026-11-02

### Fixed

- **web:** Set up the mouse again when a page reconnects

[0.20.1]: https://github.com/aluedeke/tenx/compare/v0.20.0...v0.20.1

## [0.20.0] - 2026-11-01

### Added

- **task:** Add task open --no-focus to open a window without switching

[0.20.0]: https://github.com/aluedeke/tenx/compare/v0.19.0...v0.20.0

## [0.19.0] - 2026-11-01

### Added

- **web:** Serve tenx's tasks as MCP tools at /mcp

[0.19.0]: https://github.com/aluedeke/tenx/compare/v0.18.0...v0.19.0

## [0.18.0] - 2026-10-30

### Added

- **task:** Start a task's agent with its own extra arguments
- **watch:** Leave pinned tasks out of the status bar's waiting count

[0.18.0]: https://github.com/aluedeke/tenx/compare/v0.17.2...v0.18.0

## [0.17.2] - 2026-10-23

### Fixed

- **web:** Keep the key bar and terminal still on iPad with a keyboard

[0.17.2]: https://github.com/aluedeke/tenx/compare/v0.17.1...v0.17.2

## [0.17.1] - 2026-10-23

### Fixed

- **web:** Reconnect after a tmux restart the tab noticed late

[0.17.1]: https://github.com/aluedeke/tenx/compare/v0.17.0...v0.17.1

## [0.17.0] - 2026-10-23

### Added

- **column:** Open a task's links with L and f
- **web:** Open a task's links from the chips, the header and the column

[0.17.0]: https://github.com/aluedeke/tenx/compare/v0.16.1...v0.17.0

## [0.16.1] - 2026-10-22

### Fixed

- **web:** Keep the clipboard when clicking a shell pane on iPad

[0.16.1]: https://github.com/aluedeke/tenx/compare/v0.16.0...v0.16.1

## [0.16.0] - 2026-10-21

### Added

- **agent:** Load each repo's CLAUDE.md, skills and agents in its task
- **doctor:** List repo settings and MCP files Claude can't load

[0.16.0]: https://github.com/aluedeke/tenx/compare/v0.15.0...v0.16.0

## [0.15.0] - 2026-10-19

### Added

- **web:** Dictate into the new-task and quick-task prompt

[0.15.0]: https://github.com/aluedeke/tenx/compare/v0.14.0...v0.15.0

## [0.14.0] - 2026-10-19

### Added

- **column:** Start tasks from a prompt; quick task on Ctrl+Shift+n

### Fixed

- **web:** Read Ctrl with a capital letter as Ctrl+Shift
- **web:** Give an iPad's hardware keyboard to the page on the first tap

[0.14.0]: https://github.com/aluedeke/tenx/compare/v0.13.0...v0.14.0

## [0.13.0] - 2026-10-16

### Added

- **web:** Send the column as patches after the first view
- **web:** React to clicks and filtering before the server answers

[0.13.0]: https://github.com/aluedeke/tenx/compare/v0.12.0...v0.13.0

## [0.12.0] - 2026-10-16

### Added

- **agent:** Restart open tasks' agents in place with `agent restart`
- **tmux:** Load a new config without a restart with `tmux reload`
- **tmux:** Rebuild the whole session as it was with `tmux restart`
- **web:** Reattach browser tabs after `tmux restart`

### Fixed

- **tmux:** Keep pane order when `tmux restart` rebuilds a window

### Documentation

- Give reading aloud its own README section

[0.12.0]: https://github.com/aluedeke/tenx/compare/v0.11.0...v0.12.0

## [0.11.0] - 2026-10-15

### Added

- **web:** Read the agent's last reply aloud (#13)

[0.11.0]: https://github.com/aluedeke/tenx/compare/v0.10.2...v0.11.0

## [0.10.2] - 2026-10-15

### Fixed

- **secrets:** Delete released secrets when a task's window closes

[0.10.2]: https://github.com/aluedeke/tenx/compare/v0.10.1...v0.10.2

## [0.10.1] - 2026-10-14

### Fixed

- **web:** Say there is nothing to paste instead of a clipboard refusal

[0.10.1]: https://github.com/aluedeke/tenx/compare/v0.10.0...v0.10.1

## [0.10.0] - 2026-10-13

### Added

- **web:** Show pictures programs draw in the terminal (Sixel)

### Fixed

- **watch:** Stop pictures in the terminal flickering

[0.10.0]: https://github.com/aluedeke/tenx/compare/v0.9.0...v0.10.0

## [0.9.0] - 2026-10-13

### Added

- **web:** Copy the clipboard to and from the Mac from the key bar

[0.9.0]: https://github.com/aluedeke/tenx/compare/v0.8.3...v0.9.0

## [0.8.3] - 2026-10-13

### Fixed

- **web:** Start dictation faster

[0.8.3]: https://github.com/aluedeke/tenx/compare/v0.8.2...v0.8.3

## [0.8.2] - 2026-10-13

### Fixed

- **web:** Lower the pitch of the dictation chime

[0.8.2]: https://github.com/aluedeke/tenx/compare/v0.8.1...v0.8.2

## [0.8.1] - 2026-10-13

### Fixed

- **web:** Play the dictation chime on the iPhone speaker

[0.8.1]: https://github.com/aluedeke/tenx/compare/v0.8.0...v0.8.1

## [0.8.0] - 2026-10-13

### Added

- **web:** Chime when dictation starts recording

[0.8.0]: https://github.com/aluedeke/tenx/compare/v0.7.1...v0.8.0

## [0.7.1] - 2026-10-13

### Fixed

- **web:** Column paste goes to the terminal; leave copy-mode first
- **status:** Show an agent on its window's task, not its folder's

[0.7.1]: https://github.com/aluedeke/tenx/compare/v0.7.0...v0.7.1

## [0.7.0] - 2026-10-12

### Added

- **web:** Key bar on iPad, Ctrl+V image paste and finger text selection
- **web:** Enter ends a dictation and sends it; Ctrl+M toggles the mic

### Fixed

- **web:** Keep the sign-in when opened from a link or an old address

[0.7.0]: https://github.com/aluedeke/tenx/compare/v0.6.0...v0.7.0

## [0.6.0] - 2026-10-11

### Added

- **web:** Live dictation typed at the cursor

[0.6.0]: https://github.com/aluedeke/tenx/compare/v0.5.0...v0.6.0

## [0.5.0] - 2026-10-10

### Added

- **web:** Dictate into the terminal with tenx-whisper

[0.5.0]: https://github.com/aluedeke/tenx/compare/v0.4.0...v0.5.0

## [0.4.0] - 2026-10-09

### Added

- **pr:** Wake agents on PR feedback with `tenx pr wait`
- **pr:** Resume `tenx pr wait` from the last point the agent handled
- **pr:** Show running PR waits in the column and keep their windows

[0.4.0]: https://github.com/aluedeke/tenx/compare/v0.3.3...v0.4.0

## [0.3.3] - 2026-10-09

### Fixed

- **web:** Copy from a non-Claude pane reaches the browser clipboard
- **tmux:** Let pane programs copy to the attached terminal's clipboard

[0.3.3]: https://github.com/aluedeke/tenx/compare/v0.3.2...v0.3.3

## [0.3.2] - 2026-10-07

### Fixed

- **init:** Refuse to nest a workspace in a directory of its name
- **workspace:** Re-register a moved workspace from commands inside it

[0.3.2]: https://github.com/aluedeke/tenx/compare/v0.3.1...v0.3.2

## [0.3.1] - 2026-10-07

### Fixed

- **web:** Type a dead key's composed character once

[0.3.1]: https://github.com/aluedeke/tenx/compare/v0.3.0...v0.3.1

## [0.3.0] - 2026-10-07

### Added

- **task:** Rename detached sessions to adhoc sessions (breaking)

[0.3.0]: https://github.com/aluedeke/tenx/compare/v0.2.3...v0.3.0

## [0.2.3] - 2026-10-06

### Fixed

- **web:** Paste from the key bar on iOS, where a held tap fires no click

[0.2.3]: https://github.com/aluedeke/tenx/compare/v0.2.1...v0.2.3

## [0.2.1] - 2026-10-05

### Fixed

- **web:** Keep a page in use signed in by renewing its cookie

[0.2.1]: https://github.com/aluedeke/tenx/compare/v0.2.0...v0.2.1

## [0.2.0] - 2026-10-05

### Added

- **column:** Show a task's subagents with live status
- **column:** Open a Claude subagent in Claude's own agent view
- **column:** Open subagent transcripts in a tmux window
- **column:** Switch between a task's agents as you move through them
- **column:** Mark the current task with a gutter bar
- **column:** Reject pending secrets requests with D
- **task:** Add sessions outside a repo and task send/wait/output
- **web:** Serve the column and the session to a browser with tenx web
- **web:** The page tenx web serves — the column beside the session
- **web:** Share one Work tab across every browser tab
- **web:** Drive the whole page with a mouse or touch
- **web:** Tap in the text you're editing to move the cursor there
- **web:** Paste, drop or pick images for the agent
- **web:** Paste the phone's clipboard, images included
- **web:** Encrypt and sign Web Push messages
- **web:** Install the page as an app and push when a task needs you
- **web:** Put each action on the row it acts on
- **web:** Fold the key bar away when a hardware keyboard types
- **web:** Scroll the terminal's history with a finger
- **web:** Run tenx web as a login service
- **web:** Restart the tenx web service onto a new binary
- **web:** Pick the terminal's font size and weight per device
- **web:** Draw the terminal in 12 px JetBrains Mono Light on desktops
- **web:** Draw the column in the terminal's font size and weight
- **web:** Put a header across the page with the task you're in
- **web:** Show the special keys only while the on-screen keyboard is up
- **web:** Drop the floating esc and paste keys when no keyboard is up
- **web:** Mark the current task with a gutter bar, as the TUI does
- **web:** Make the column's forms real web forms
- **web:** Show a closed task's empty screen and mark what's shown
- **web:** Give the header more room on desktops
- **web:** Give the column's forms sections, chips and an action bar
- **web:** Reject a task's pending credential requests from the web
- **web:** Open terminal links in the system browser, not in the app
- **web:** Move the column's cursor before the server answers
- **web:** List detached sessions and create tasks without repos
- **web:** Log what the paste key finds, for debugging on a phone

### Fixed

- **column:** Stop listing Claude Code's internal helpers as subagents
- **column:** Keep a subagent running while it waits on its own work
- **column:** Keep switching to a subagent once Claude summarizes it
- **column:** Drop finished subagents when Claude does
- **column:** Show a paused background subagent as running again
- **column:** Tell apart same-named tasks in different workspaces
- **column:** Move the current-task marker onto a shown closed task
- **git:** Base new tasks on the default branch as last fetched
- **agent:** Resume Claude in task paths with dots or underscores
- **web:** Serve the manifest and icons without the cookie
- **web:** Keep the keyboard up when pasting on a phone
- **web:** Load the service reliably when replacing or restarting it
- **web:** Draw bold terminal text in the real bold face
- **web:** Keep the on-screen keyboard up when tapping the key bar
- **web:** Type dictation and text suggestions once, not per word
- **web:** Keep the whole screen after switching apps on an iPad
- **web:** Reopen the app on the task it was showing
- **web:** Show a web form's title inside its frame
- **web:** Scroll the task list to keep the selection in view
- **web:** Answer a secrets request from its notification, keyboard up
- **web:** Stop handing iOS links to Safari with an invalid address
- **web:** Paste into the terminal once, not once per handler
- **column:** Show a secrets request that arrives while the list is open
- **web:** Show the key bar's paste key as paste, not as a clipboard
- **web:** Paste copied text and page selections from the key bar

### Changed

- **column:** Read the task list through a shared snapshot module
- **column:** Describe the column as data for other front ends
- **tmux:** Let a column follow a session grouped with tenx
- **watch:** Decide notification edges in tenx-core

### Documentation

- **web:** The protocol between tenx web and its page

[0.2.0]: https://github.com/aluedeke/tenx/compare/v0.1.0...v0.2.0

## [0.1.0] - 2026-09-05

First public release.

### Added

- Workspaces: a directory of bare git clones plus a `tasks/` folder, registered globally so the column sees every workspace.
- Tasks: one branch and worktree per repo, a `TASK.md`, and a tmux window with Claude Code, an editor and a shell. Repos can be added to or detached from a task after creation.
- A single tmux session on a dedicated socket with a generated config; the user's own tmux config is untouched.
- The column: every task across every workspace, grouped by attention, fuzzy-filtered, with keys for open, new, rename, edit repos, close, unlock secrets and delete. `tenx` draws it beside the session it embeds, in one process that owns the terminal; `Ctrl+w` moves between the two.
- Live task state from Claude Code's session registry and tmux's bell flag: Blocked, Signaled, Working, Done, Idle. No hooks installed.
- The attention watcher: desktop notifications when a task starts waiting, per-window status in the tmux status bar, PR and listening-port chips, and a log pane for background agents.
- Sweep and pin: close windows nobody is waiting on, keep conversations resumable.
- `tenx secrets`: per-task credentials via `age` and `sops`, safe to call from an agent, values never written to stdout. Adopts repos that already use sops.
- `tenx secrets decrypt`/`set` from an agent block until a human fulfils the request (`--timeout`, default 100 s; `--no-wait` to enqueue and return), so the agent resumes the moment a secret lands. `tenx secrets cancel <name>|--all` and the overlay's `:cancel` withdraw a request; a waiting agent is told it was withdrawn.
- `tenx standup`: a summary of recent activity across tasks, with a `/standup` skill to format it.
- `/tenx` skill for Claude Code sessions, installed by `tenx init`.
- `--ws-dir` on every mutating command and `tenx task list --json` for scripts and other front ends.
- CI on macOS and Ubuntu with an end-to-end test against a throwaway tmux server.
- Logo: the Lanes mark (four task bars, one stopped with an amber dot), lockup and favicons under `docs/logo/`.
- An animated README demo and an asciinema cast, generated by playing a scripted scene against fixture data through the real widgets (`make demo`), never recorded.
- Desktop notifications carry the mark as their icon (`terminal-notifier` and `notify-send`), and the column's first-run screen draws it in text next to the wordmark.
- Releases via cargo-dist: static binaries for macOS and Linux (Intel and ARM), a shell installer, and a Homebrew formula in `aluedeke/homebrew-tap` that depends on tmux. `make release auto` cuts one, with the version and this changelog derived from the commits.
- `tenx` says when the running session was started by an older tenx and needs a restart to pick up the new binary.
- **task:** Pre-approve Claude Code's trust dialog for new tasks
- **core:** Agent-agnostic session events, transcripts, and codex parsing
- **agents:** Uniform session registry fed by each agent's hooks/extension
- **standup:** Include Codex and pi activity
- **init:** Portable skills and AGENTS.md for Codex and pi
- **agents:** Global default agent and column :agent, with full docs
- **tui:** Pick the agent in the new-task form
- **column:** N jumps to the next task that needs you, A/D answer (breaking)
- **column:** Create a workspace from the column with W or :init
- **column:** Pick the workspace in the new-task form
- **column:** Live clone progress, off the UI thread, on a Work tab
- **column:** A new task opens without taking over your terminal
- **column:** List every key with ? or :help
- **secrets:** Ask with `need --why`, answer all at once, one passphrase
- **init:** Keep installed skills current in every workspace
- **column:** Answer secrets in a popup that keeps the column live
- **column:** Draw the secrets popup in the column's colours
- **client:** Make OSC 8 hyperlinks in task panes clickable
- **doctor:** Report whether the terminal sends Shift+Enter
- **column:** Color each workspace's name to tell projects apart

### Changed

- The package is `tenx-cli` (the crates.io name `tenx` belongs to an unrelated project). The binary is still `tenx`.
- The path embedded in the generated tmux config is the one tenx was invoked by, not the resolved executable, so a package manager's `bin/tenx` symlink survives upgrades on Linux too.

### Fixed

- **status:** Detect permission prompts from a parked turn's worker
- **status:** Read a parked turn's status from its worker, not the pane
- **watch:** A killed watcher no longer blocks the next one as a zombie
- Adapt multi-agent support to the client-column refactor
- **status:** Answer and status follow the real permission dialog
- **column:** List workspaces registered while the client runs
- **sweep:** A task's window is the task's, not whatever shares its name (breaking)
- **git:** Serialise bare-repo writes and recover interrupted clones
- **secrets:** Store pasted secret values without terminal escape codes
- **client:** Make Shift+Enter insert a newline in agents

### Documentation

- **demo:** Play a whole client session in the README demo
- **demo:** Claude Code sessions on the right, a task created on camera
- Describe multi-agent support
- Document every column key, command and form

[0.1.0]: https://github.com/aluedeke/tenx/releases/tag/v0.1.0
