# 投稿の作成

本文と投稿先を選び、その場で投稿する。失敗した場合は入力を残し、送り直せるようにする。

## Sub-features

- `post-now`: 選んだ投稿先すべてに投稿する。
- `post-failure`: 失敗を知らせ、本文を残す。
- `post-empty`: 本文がなければ送らない。

## How to get to it (user POV)

- ダッシュボードの「投稿の作成」で「投稿する」を押す。

## Driving it with agent-browser

Preconditions: [ログイン](login.md) 済み。

- **今すぐ投稿。** 2件の投稿先に1回ずつ届く。

```bash
agent-browser open "$URL/"
agent-browser wait 'input[name=sns-target]'
agent-browser fill '#post-text' '検証投稿 今すぐ'
agent-browser click '#post-btn'
agent-browser wait --text 'すべての投稿先に投稿しました'
test "$(grep -c '検証投稿 今すぐ' "$E/sns.jsonl")" = 2
agent-browser screenshot "$E/post-now.png"
```

- **失敗。** エラーが出て、本文が残る。

```bash
agent-browser fill '#post-text' '検証投稿 [FAIL]'
agent-browser click '#post-btn'
agent-browser wait --text '失敗した投稿先があります'
test "$(agent-browser get value '#post-text')" = '検証投稿 [FAIL]'
agent-browser screenshot "$E/post-failure.png"
```

- **未入力。** 案内が出て、何も送られない。

```bash
before=$(wc -l < "$E/sns.jsonl")
agent-browser fill '#post-text' ''
agent-browser click '#post-btn'
agent-browser wait --text '本文を入力してください'
test "$(wc -l < "$E/sns.jsonl")" = "$before"
```

## Gotchas

- 投稿先ごとに別の要求が届く。Mastodon は本文を `status`、Misskey は `text` に入れる。
