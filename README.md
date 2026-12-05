# diagwalk

English | [日本語](README.ja.md)

Read an [archify](https://archify.si) diagram in your terminal: step through it,
follow relations, open the code behind each box, and ask questions right where you
are looking. It is a skill for Claude Code and Codex: ask the agent
`/diagwalk <what you want to understand>`, and it researches the topic, writes an
archify diagram, and opens it beside your conversation.

![diagwalk showing a sequence diagram in the terminal](docs/screenshot.png)

> The interface is in English, or in Japanese when the first set of `LC_ALL`,
> `LC_MESSAGES` and `LANG` starts with `ja`. On macOS, if none of them is set,
> the system language decides. Answers come in the language you ask in.

## What you can do

- **Talk about what you see.** With the MCP server registered ([below](#let-the-agent-see-your-screen-mcp)),
  the agent in your conversation sees the box you are looking at, and moves your screen
  to the places it explains. Ask "what does this do?" and it knows what "this" is.
- **Walk the diagram.** Select boxes and lines with the arrow keys, play the steps
  one by one (`space`, `n`/`b`), trace upstream, downstream and paths between boxes.
  Architecture, workflow, sequence, dataflow, lifecycle, ERD, class, tree,
  timeline and waterfall diagrams are supported. Boxes and lines that archify marks
  as added, changed or removed carry `+`, `~` or `−`, in color.
- **See the evidence.** `o` opens the source lines a box is based on (`path:line`,
  at the revision the diagram was made from). The side pane shows what each cited
  line says. In a diagram about code, a box that cites none says "No sources", and a
  cited file that has changed since then (committed or being edited) says "changed
  since"; in its code, `w` shows the file as it is now.
- **Ask where you are.** `?` asks about the selected box, line or sentence of an
  earlier answer. Questions and answers stay attached to that place and are saved
  next to the diagram. `Tab` after `?` asks a *deep* question: it forks the agent
  conversation that built the diagram and lets the agent read the code.
- **Fix it while open.** When the diagram's file changes, the open window reads it
  again. Questions stay on the places still in the diagram.
- **Switch to the browser.** `H` opens the same state in archify's HTML viewer.
- **Send to ArtiTail.** With an [ArtiTail](https://github.com/mh-mobile/artitail) URL in
  `~/.diagwalk/artitail-url` (`echo https://artitail.<tailnet>.ts.net > ~/.diagwalk/artitail-url`),
  `P` sends the diagram's HTML and shows the URL to view it.
  Where it went is kept beside the diagram in `.artitail`, so sending a changed diagram again adds a
  version to the same artifact. It is sent with `curl` (without `~/.curlrc` or a proxy).
- **Wrap up.** `Q` drafts notes from your questions and answers, and tells the
  conversation beside where they are when its relay is open.

Keys are always shown at the bottom of the screen; `h` lists the rest, and `esc`
undoes any of them.

## Requirements

- macOS (Linux should work but is untested), a terminal with 100 × 35 cells or more.
- [archify](https://archify.si) (installed separately) and Node.js 18+.
- Homebrew, or Rust via [rustup](https://rustup.rs). From a clone, the first run builds diagwalk (about a
  minute) and installs the pinned toolchain if needed.
- Claude Code or Codex for `/diagwalk` and for questions.
- To open beside the agent automatically: tmux, Rex, or Ghostty on
  macOS (tested with 1.4). Elsewhere the agent gives you one line to paste.

## Install

With Homebrew (macOS or Linux; builds from source):

```sh
brew install mh-mobile/tap/diagwalk
diagwalk doctor
```

Or from a clone (needs [rustup](https://rustup.rs)):

```sh
git clone https://github.com/mh-mobile/diagwalk.git ~/diagwalk
~/diagwalk/run doctor   # builds it first the first time (about a minute)
```

`doctor` only checks what diagwalk needs; it changes nothing. When one of these is
missing, it prints the line that fixes it, with the paths of this install:

- archify (`npx -y skills@latest add …`)
- the skill links for Claude Code and Codex (`ln -s …`)
- the MCP registrations that let the agent see your screen (`claude mcp add …`,
  `codex mcp add …`; see [below](#let-the-agent-see-your-screen-mcp))

Run those lines, then `doctor` again. Agents that aren't installed are skipped.
With Homebrew, read `~/diagwalk/run` below as `diagwalk`, and
`~/diagwalk/target/release/diagwalk` as `$(brew --prefix)/bin/diagwalk`.

Then, in a new agent session, type `/diagwalk` with a topic, for example
`/diagwalk how a request reaches the database`. In Codex, mention the skill as
`$diagwalk`.

You can also open diagrams directly:

```sh
~/diagwalk/run diagram.json --repo path/to/repo   # build the HTML with archify and open it
~/diagwalk/run path/to/folder                     # open the diagrams in a folder, in name order
~/diagwalk/run                                    # open the topic folder in ~/.diagwalk with the newest diagram
~/diagwalk/run --help
```

## Let the agent see your screen (MCP)

`diagwalk mcp` is an MCP server. Register it, and the agent in your conversation can
see what you are looking at in the diagwalk window beside it, and point at things
there. Build once (`~/diagwalk/run --help` does it), then register the built binary,
not `run` (Codex waits only 10 seconds for an MCP server to start):

```sh
claude mcp add --scope user diagwalk -- ~/diagwalk/target/release/diagwalk mcp   # Claude Code
codex mcp add diagwalk -- ~/diagwalk/target/release/diagwalk mcp                  # Codex
```

- **`look`:** what you are looking at now: the selected box or line, the mode,
  highlighted boxes, the code on screen, the question you are typing, and the Q&A
  there. Ask "what does this do?" and the agent knows what "this" is.
- **`diagram`:** every box, line, view and cited source, with ids.
- **`show`:** the agent moves your screen to a box, a line, a view or the cited code
  while it explains, with a short note. `esc` takes you back to where you were. It
  won't move the screen while you are typing.
- **`answer`:** the agent attaches an answer to a place on the diagram. It is saved
  with your other Q&A, marked "from the conversation".

With several windows open, the agent picks the one opened from its conversation
(`--session`).

To ask the conversation itself, press `Tab` twice after `?` (`@`): the agent answers
in the conversation and attaches the answer with `answer`. In Claude Code the message
goes through Claude Code's inbox from the diagwalk MCP server, so it is delivered even
in bypass-permissions mode, where Claude Code holds messages from outside processes.
In Codex the diagwalk MCP server sends it with `codex queue`, once the agent has called a
diagwalk tool, and `@` is offered only while that conversation is open (Codex would run a
message queued to a closed conversation the next time it is opened). If sending takes too
long, diagwalk says the question may not have arrived and keeps waiting for its answer
instead of dropping it.

The question goes to the agent like any other message, so the agent reads it with that
conversation's current permissions. diagwalk asks it to investigate read-only and to ask
you in the conversation before changing anything.

Codex starts MCP servers with only a few environment variables (`HOME`, `PATH`, `USER`,
`SHELL`, `TMPDIR` and the like). If you run Codex with `CODEX_HOME`, or point diagwalk at
another codex with `DIAGWALK_CODEX`, pass them when you register the server, or `codex
queue` looks in `~/.codex`:

```sh
codex mcp add diagwalk --env CODEX_HOME="$CODEX_HOME" -- ~/diagwalk/target/release/diagwalk mcp
```

## What leaves your machine

Diagrams, notes and Q&A are stored locally, in one folder per topic
(`~/.diagwalk/<date>-<topic>/`). When you ask a
question, diagwalk sends it to the agent that built the diagram (`claude -p` or
`codex exec`), so it reaches that agent's model provider:

- **`?`:** the diagram (titles, boxes, lines, notes), the code around the cited
  lines, the lines visible in the code view (of the file as it is now after `w`,
  uncommitted changes included), `git grep` hits for names in the question, and
  earlier Q&A at that place.
  No tools are given to Claude. Codex can't run without tools, so it runs read-only,
  but its sandbox does not limit which files it can read.
- **Deep question (`Tab`):** the above, plus the conversation that built the diagram
  and any files the agent reads. Claude is limited to Read, Grep and Glob inside
  `--repo`. Codex runs read-only, but its sandbox does not limit which files it can
  read.
- **`Q`:** the titles and lines of the diagrams you asked about, and all of their Q&A,
  to draft the notes, with the same tools as for `?`.
- **Building with `/diagwalk`:** the agent checks the diagram with `--print`, which
  shows it as text with what each cited line says (secret-looking values hidden).
  That goes to the agent's model provider like the rest of the conversation.
- **MCP (`look`, `diagram`), if you register it:** the agent gets what is on your
  screen: the diagram, the selected place, the code lines visible in the code view,
  what you are typing, and the Q&A there. It goes to the agent's model provider like
  the rest of the conversation. So do questions you send to the conversation (`@`),
  and where the notes are when you finish with `Q`.

- **`P`, if an ArtiTail URL is written:** the diagram's HTML goes to the ArtiTail at that URL. The HTML
  includes what the cited lines say. Use `http://` only for localhost or inside a tailnet.

Don't put secrets in diagrams. Files whose names look like secrets are not sent as
`git grep` hits, and `w` doesn't open them. In the hits that are sent, the value is replaced with `***` where a
line sets a name that looks like a secret, and in a password in a URL or a Bearer token.
Both are guesses from names and shapes, not a guarantee.

## Credits

- [archify](https://github.com/tt-a1i/archify) (Apache-2.0) makes the diagrams.
  diagwalk reads the HTML it builds.
- The idea of asking questions attached to a place, and returning to the main
  thread, comes from [understand-mode](https://github.com/fkubota/understand-mode)
  (MIT). No code is copied.

## License

MIT OR Apache-2.0, at your option.
