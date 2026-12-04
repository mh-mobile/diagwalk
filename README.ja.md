# diagwalk

[English](README.md) | 日本語

[archify](https://archify.si) の図を、ターミナルで動かしながら読む道具です。1 手ずつ
再生し、つながりをたどり、箱の根拠のコードを開き、見ているその場所で質問できます。
Claude Code と Codex のスキルとして動きます。エージェントに
`/diagwalk <理解したいこと>` と頼むと、エージェントが調べて archify の図を作り、
会話の隣に開きます。

![ターミナルでシーケンス図を表示している diagwalk](docs/screenshot.png)

> 画面は英語です。`LC_ALL`、`LC_MESSAGES`、`LANG` のうち、値が入っている最初のものが
> `ja` で始まれば日本語になります。macOS では、どれも設定されていなければ、
> システムの言語で決まります。答えは、質問した言語で返ります。

## できること

- **見ているものについて話す。** MCP サーバーを登録すると（[下](#エージェントに画面を見せるmcp)）、
  会話のエージェントが、あなたの見ている箱を見て、説明している場所へ画面を動かします。
  「これは何をしている？」と聞けば、「これ」が何かが通じます。
- **図を歩く。** 矢印キーで箱や線を選び、手順を 1 手ずつ再生し（`space`、`n`/`b`）、
  上流、下流、箱と箱のあいだの道筋をたどります。アーキテクチャ、ワークフロー、
  シーケンス、データフロー、ライフサイクル、ERD、クラス、ツリー、タイムライン、
  ウォーターフォールの図に対応しています。
- **根拠を見る。** `o` で、箱のもとになったソースの行を開きます（`path:line`。図を
  作ったときの版のコード）。コードの図で、根拠の行を示していない箱には「根拠なし」と
  出ます。図のあとで変わったファイル（コミットされた、または作業中）の根拠には
  「図のあとで変更」と出ます。
- **その場で聞く。** `?` で、選んでいる箱や線、前の答えの 1 文について質問します。
  問答はその場所に付いたまま、図の隣に保存されます。`?` のあと `Tab` で*深い*質問に
  なり、図を作った会話を写して、エージェントにコードを読ませて答えさせます。
- **開いたまま直す。** 図のファイルが変わると、開いている窓がそのまま読み直します。
  問答は、図に残っている場所に付いたままです。
- **ブラウザーに切り替える。** `H` で、同じ状態を archify の HTML ビューアーで開きます。
- **まとめる。** `Q` で、問答からまとめを下書きします。

キーは画面の下にいつも出ています。ほかのキーは `h` で一覧でき、どのキーも `esc` で
戻せます。

## 必要なもの

- macOS（Linux でも動くはずですが、試していません）。100 × 35 マス以上の端末。
- [archify](https://archify.si)（別に入れる）と Node.js 18 以上。
- Homebrew か、[rustup](https://rustup.rs) で入れた Rust。clone から使う場合は、
  初めて開くときに diagwalk をビルドし（1 分ほど）、決まった版の Rust がなければ
  それも入れます。
- `/diagwalk` と質問のために、Claude Code か Codex。
- エージェントの隣に自動で開くには、tmux、Rex、または macOS の Ghostty（1.4 で確認）。
  それ以外では、エージェントが貼り付ける 1 行を渡します。

## 入れ方

Homebrew で（macOS か Linux。ソースからビルドします）：

```sh
brew install mh-mobile/tap/diagwalk

# archify がなければ
npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes

ln -s "$(brew --prefix)/opt/diagwalk/share/diagwalk" ~/.claude/skills/diagwalk   # Claude Code
ln -s "$(brew --prefix)/opt/diagwalk/share/diagwalk" ~/.agents/skills/diagwalk   # Codex
```

以下のコマンドでは、`~/diagwalk` を `$(brew --prefix)/opt/diagwalk/share/diagwalk` に、
`~/diagwalk/target/release/diagwalk` を `$(brew --prefix)/bin/diagwalk` に読み替えて
ください。

または clone から（[rustup](https://rustup.rs) が要ります）：

```sh
git clone https://github.com/mh-mobile/diagwalk.git ~/diagwalk

# archify がなければ
npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes

# Claude Code
ln -s ~/diagwalk ~/.claude/skills/diagwalk
# Codex（と、~/.agents/skills を読むほかのエージェント）
ln -s ~/diagwalk ~/.agents/skills/diagwalk
```

入れたら、新しいエージェントの会話で `/diagwalk` に続けて話題を打ちます。たとえば
`/diagwalk リクエストがデータベースに届くまで`。Codex では、スキルを `$diagwalk` と
書いて呼びます。

図を直接開くこともできます：

```sh
~/diagwalk/run diagram.json --repo path/to/repo   # archify で HTML を作って開く
~/diagwalk/run path/to/folder                     # フォルダーの図を、名前の順に開く
~/diagwalk/run                                    # ~/.diagwalk で、いちばん新しい図がある話題のフォルダーを開く
~/diagwalk/run --help
```

## エージェントに画面を見せる（MCP）

`diagwalk mcp` は MCP サーバーです。登録すると、会話のエージェントが、隣の diagwalk の
窓であなたが見ているものを読み、そこを指せるようになります。一度ビルドしてから
（`~/diagwalk/run --help` でビルドされます）、`run` ではなくビルドした本体を登録します
（Codex は MCP サーバーの起動を 10 秒しか待たないためです）：

```sh
claude mcp add --scope user diagwalk -- ~/diagwalk/target/release/diagwalk mcp   # Claude Code
codex mcp add diagwalk -- ~/diagwalk/target/release/diagwalk mcp                  # Codex
```

そろっているかは `~/diagwalk/run doctor` で見られます。archify、Node.js、スキルのリンク、
MCP の登録を並べ、足りないものには直す 1 行を出します。何も変えません。

- **`look`：** 今見ているもの。選んでいる箱や線、モード、光っている箱、画面のコード、
  打ちかけの質問、そこでの問答。「これは何をしてる？」と聞けば、エージェントは
  「これ」が何かを知っています。
- **`diagram`：** すべての箱、線、見どころ、根拠の行を、id 付きで。
- **`show`：** エージェントが説明しながら、あなたの画面を箱、線、見どころ、根拠の
  コードへ動かし、短い一言を添えます。`esc` で元の場所に戻ります。あなたが打って
  いる間は、画面を動かしません。
- **`answer`：** エージェントが、答えを図の場所に付けます。ほかの問答と一緒に保存され、
  「会話から」の印が付きます。

窓をいくつも開いているときは、エージェントは自分の会話から開いた窓（`--session`）を
選びます。

会話そのものに聞くには、`?` のあと `Tab` を 2 回押します（`会`）。エージェントは会話の
中で答え、`answer` で答えを図に付けます。Claude Code では、diagwalk の MCP サーバーから
Claude Code の受信箱を通して届けます。なので、外のプロセスからのメッセージを
Claude Code が保留するバイパスモードでも届きます。Codex では、エージェントが diagwalk の
道具を一度呼んだあと、diagwalk の MCP サーバーが `codex queue` で送ります。`会` は、
その会話が開いている間だけ出ます（閉じた会話に貯めたメッセージは、次に開いたとき
Codex が実行してしまうためです）。送るのに時間がかかりすぎたときは、質問を捨てずに、
届いていないかもしれないと伝えたうえで答えを待ち続けます。

質問は、ほかのメッセージと同じようにエージェントに届くので、エージェントはその会話の
いまの権限で読みます。diagwalk は、調べるのは読むことだけにし、何かを変える前には会話で
あなたに尋ねるよう、エージェントに頼みます。

Codex は、MCP サーバーをごく少ない環境変数（`HOME`、`PATH`、`USER`、`SHELL`、`TMPDIR`
など）だけで起動します。`CODEX_HOME` を設定して Codex を使っている場合や、
`DIAGWALK_CODEX` で別の codex を使わせている場合は、登録するときに渡してください。
渡さないと、`codex queue` は `~/.codex` を見ます：

```sh
codex mcp add diagwalk --env CODEX_HOME="$CODEX_HOME" -- ~/diagwalk/target/release/diagwalk mcp
```

## 外に渡るもの

図、まとめ、問答は、手元の話題ごとのフォルダー（`~/.diagwalk/<日付>-<話題>/`）に
保存されます。質問すると、diagwalk は図を作ったエージェント（`claude -p` か
`codex exec`）に送るので、そのエージェントのモデルの提供元に届きます：

- **`?`：** 図（題、箱、線、注記）、根拠の行のまわりのコード、質問に出てくる名前の
  `git grep` の結果、その場所でのこれまでの問答。Claude には道具を渡しません。Codex は
  道具なしでは動かないので、読むだけのモードで動きますが、そのサンドボックスは読める
  ファイルを制限しません。
- **深い質問（`Tab`）：** 上のものに加えて、図を作った会話と、エージェントが読んだ
  ファイル。Claude は `--repo` の中の Read、Grep、Glob だけに制限します。Codex は
  読むだけのモードで動きますが、そのサンドボックスは読めるファイルを制限しません。
- **`Q`：** 質問した図の題と線、そこでの問答のすべて。まとめを下書きするためで、道具は
  `?` と同じです。
- **MCP（`look`、`diagram`）を登録した場合：** エージェントは画面に出ているものを
  受け取ります。図、選んでいる場所、コードの画面に見えている行、打っている文字、
  そこでの問答。これらは会話のほかの部分と同じく、エージェントのモデルの提供元に
  届きます。会話に送った質問（`会`）も同じです。

図に秘密を書かないでください。名前が秘密のファイルに見えるものは、`git grep` の結果
として送りません。送る結果のうち、秘密らしい名前に値を入れる行と、URL の中のパスワード、
Bearer トークンは、値を `***` に置き換えます。どちらも名前と形からの推測で、確実ではありません。

## クレジット

- [archify](https://github.com/tt-a1i/archify)（Apache-2.0）が図を作ります。diagwalk は
  archify が作った HTML を読みます。
- 場所に付けて質問し、本筋に戻るという考え方は、
  [understand-mode](https://github.com/fkubota/understand-mode)（MIT）から得ました。
  コードは写していません。

## ライセンス

MIT か Apache-2.0 の、好きなほうを選べます。
