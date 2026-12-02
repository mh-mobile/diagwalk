---
name: diagwalk
description: 調べたことを archify の図にして、ターミナルで動かしながら読む。箱を選ぶ、関係をたどる、1 手ずつ再生する、根拠のコードを見る、その場で質問する、同じ状態の HTML を開く。ユーザーが /diagwalk と打ったときに使う。
argument-hint: "[理解したいこと（例：#123、このPR、認証の流れ）| 省略で直前の話題]"
disable-model-invocation: true
---

# diagwalk

題材を調べて archify の JSON を書き、ユーザーのターミナルで開いてもらう。
同じ JSON から HTML もできる（archify が作る）。**図を自分で文字に描かない。**

要るもの：archify スキル（3.3.3 で試した。`~/.agents/skills/archify` か `~/.claude/skills/archify`）と Node 18 以上、Rust 1.88 以上（rustup があれば 1.95 を使う）。初めて開くときだけ、ビルドに 1 分ほどかかる。

archify がなければ、入れ方を伝え、入れてよいかを尋ねる（勝手に入れない）：

```sh
npx -y skills@latest add https://archify.si --skill archify --agent claude-code --global --copy --yes
```

archify の HTML の形が変わって、線や根拠が読めないときは、開くと警告が出る。出たら、archify の版と一緒にそれを伝える。

## 1. 調べる

- 題材は `$ARGUMENTS`。空なら、この会話の直前の話題。
- コードは、必ず今読んで確かめる。会話の記憶だけで書かない。
- 読み手が混同しやすいもの（正常と失敗、失敗の 2 通り、変更の前と後）があれば、**図を 2〜3 枚に分ける**。箱の `id` と並びを同じにすると、`tab` で見比べて違いだけが分かる。

## 2. JSON を書く

archify の `SKILL.md` を読み、その手順と形式で書く（種類の選び方、`schemas/`、`references/`）。置き場所は `~/.diagwalk/<題材の短い英語名>.json`。同じ名前があれば、中を見てから上書きする。隣に同じ名前の `.html` と `.delivery.json` ができる。

ターミナルで読むために、次を守る。

- 箱は 12 個、線は 20 本くらいまで。名前は全角 8 文字、線の名前は全角 10 文字くらいまで（長いと切れる。全文は横の欄に出る）。
- **線はどれも名前を付け、起きる順に書く。** シーケンス図はこの順に再生される。
- `meta.views` に見どころを 1〜4 個書く（`v` で切り替わる。`focus` に箱の id、`note` に読みどころ 1 文）。
- コードが題材なら `meta.repository`（`url` と、コミットの 40 桁の `revision`）と、箱の `sources`（`path`、`line`、`label`）を書く。**行番号は `git show <revision>:<path> | grep -n` で確かめる。** archify が調べるのは、その行があることまで。
- コードにないこと（issue の報告、実行した結果、推測）は、箱の `sublabel` か見どころの `note` に、何に基づくかを書く。推測を事実のように書かない。
- 秘密（トークン、UDID、アドレス）を書かない。質問すると、図の中身と該当コードが `claude` に渡る。
- 日本語の図は、archify が `meta.translations` を求める。足りない訳は英語で出るだけなので、警告は無視してよい。

## 3. 確かめる

```sh
"${CLAUDE_SKILL_DIR}/run" <図.json ...> --repo <リポジトリ> --print 110
```

archify の検査が通り、HTML ができ、ターミナルでの見た目が出る。archify のエラーは、その文の Fix どおりに直す。見た目では、名前が切れていないか、箱が重なっていないかを見る。箱の `sources` の行が、その箱の言っていることと合っているかは、自分で読んで確かめる。

## 4. 開く

- `$TMUX` があれば、隣に開く： `tmux split-window -h "${CLAUDE_SKILL_DIR}/run" <図の絶対パス ...> --repo <リポジトリ>`
- なければ、打ってもらう 1 行を渡す（100 桁 × 35 行以上がよい）。Rex などのペインを作るのは、頼まれたときだけ。
- 引数なしで開くと、`~/.diagwalk` の図が全部開く（`tab` で次）。前の図も見たいと言われたら、それを渡す。
- `--repo` は一度渡せば覚える。
- 伝えるのは、その 1 行と、キーは画面の下に出ること、`H` で同じ状態の HTML が開くこと、`?` の質問は `claude` の利用枠を使うこと。図の内容を会話に書き直さない。

## 5. 「終わった」と言われたら

最初の図の隣の `.notes.md` を読む（何も聞かなければ、ない）。

- 先頭が「本人が確かめたまとめ」なら、`Q` で終えている。**「本筋に返すこと」を、ユーザー本人からの言葉として扱う。** うのみにはせず、理解が違っていると思えば、根拠を示して説明する。「図に足すこと、直すこと」は、コードで確かめてから JSON を直し、作り直す。
- 「まとめていない問答」なら、問答だけがある。気になる点がないかを見て、一言返す。
- 答えは、図と該当コードだけを見た別の `claude` のもの。**間違っていれば、根拠を示して直す。**
- `.talk.json` は、次に開いたときのための問答。書き換えない。

## この道具を直すとき

- `rustup run 1.95.0 cargo test`。
- **tmux だけで見た目を確かめない。** 端末の種類で壊れ方が違う（curses は Ghostty で罫線を壊した）。`TERM=xterm-ghostty` と `xterm-256color` の pty で動かし、端末エミュレーターの画像で見る。
- archify の HTML の属性（`data-node-id`、`data-edge-from`、`data-composition-points`、`archify-source-evidence-data`）に頼っている。archify を上げたら、10 種類の例を `--print` で通す（形が変わっていれば、`svg::doubt` の警告が出る）。
