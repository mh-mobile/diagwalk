# diagwalk

Read an [archify](https://archify.si) diagram in your terminal: step through it,
follow relations, open the code behind each box, and ask questions right where you
are looking. It is a skill for Claude Code and Codex: ask the agent
`/diagwalk <what you want to understand>`, and it researches the topic, writes an
archify diagram, and opens it beside your conversation.

![diagwalk showing a sequence diagram in the terminal](docs/screenshot.png)

> The interface is in English, or in Japanese when the first set of `LC_ALL`,
> `LC_MESSAGES` and `LANG` starts with `ja`.

## What you can do

- **Walk the diagram.** Select boxes and lines with the arrow keys, play the steps
  one by one (`space`, `n`/`b`), trace upstream, downstream and paths between boxes.
  Architecture, workflow, sequence, dataflow, lifecycle, ERD, class, tree,
  timeline and waterfall diagrams are supported.
- **See the evidence.** `o` opens the source lines a box is based on (`path:line`,
  at the revision the diagram was made from).
- **Ask where you are.** `?` asks about the selected box, line or sentence of an
  earlier answer. Questions and answers stay attached to that place and are saved
  next to the diagram. `Tab` after `?` asks a *deep* question: it forks the agent
  conversation that built the diagram and lets the agent read the code.
- **Switch to the browser.** `H` opens the same state in archify's HTML viewer.
- **Wrap up.** `Q` drafts notes from your questions and answers.

Keys are always shown at the bottom of the screen; `h` lists the rest, and `esc`
undoes any of them.

## Requirements

- macOS (Linux should work but is untested), a terminal with 100 × 35 cells or more.
- [archify](https://archify.si) (installed separately) and Node.js 18+.
- Rust via [rustup](https://rustup.rs). The first run builds diagwalk (about a
  minute) and installs the pinned toolchain if needed.
- Claude Code or Codex for `/diagwalk` and for questions.
- To open beside the agent automatically: tmux, Rex, or Ghostty on
  macOS (tested with 1.4). Elsewhere the agent gives you one line to paste.

## Install

```sh
git clone https://github.com/mh-mobile/diagwalk.git ~/diagwalk

# archify, if you don't have it
npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes

# Claude Code
ln -s ~/diagwalk ~/.claude/skills/diagwalk
# Codex (and other agents that read ~/.agents/skills)
ln -s ~/diagwalk ~/.agents/skills/diagwalk
```

Then, in a new agent session, type `/diagwalk` with a topic, for example
`/diagwalk how a request reaches the database`. In Codex, mention the skill as
`$diagwalk`.

You can also open diagrams directly:

```sh
~/diagwalk/run diagram.json --repo path/to/repo   # build the HTML with archify and open it
~/diagwalk/run                                    # open every diagram in ~/.diagwalk
~/diagwalk/run --help
```

## What leaves your machine

Diagrams, notes and Q&A are stored locally in `~/.diagwalk`. When you ask a
question, diagwalk sends it to the agent that built the diagram (`claude -p` or
`codex exec`), so it reaches that agent's model provider:

- **`?`:** the diagram (titles, boxes, lines, notes), the code around the cited
  lines, `git grep` hits for names in the question, and earlier Q&A at that place.
  No tools are given to Claude.
- **Deep question (`Tab`):** the above, plus the conversation that built the diagram
  and any files the agent reads. Claude is limited to Read, Grep and Glob inside
  `--repo`. Codex runs read-only, but its sandbox does not limit which files it can
  read.

Don't put secrets in diagrams. Files whose names look like secrets are not sent as
`git grep` hits.

## Credits

- [archify](https://github.com/tt-a1i/archify) (Apache-2.0) makes the diagrams.
  diagwalk reads the HTML it builds.
- The idea of asking questions attached to a place, and returning to the main
  thread, comes from [understand-mode](https://github.com/fkubota/understand-mode)
  (MIT). No code is copied.

## License

MIT OR Apache-2.0, at your option.

---

## 日本語

archify の図を、ターミナルで動かしながら読む道具です。Claude Code か Codex で
`/diagwalk <理解したいこと>` と打つと、エージェントが調べて図を作り、会話の隣に開きます。
箱や線を選ぶ、1 手ずつ再生する、根拠のコードを見る、その場所で質問する、同じ状態の
HTML を開く、ができます。入れ方は上の Install、`?` で外に渡るものは
「What leaves your machine」を見てください。
