# 予約

投稿を予約し、一覧で確かめ、時刻の前に投稿や削除ができる。時刻が来ると自動で投稿する。

## Sub-features

- `schedule-next`: 次の投稿枠に予約する。投稿先ごとに1件できる。
- `schedule-post-now`: 予約をその場で投稿する。
- `schedule-delete`: 予約を消す。
- `schedule-auto`: 時刻が来た予約をサーバーが投稿する。

## How to get to it (user POV)

- ダッシュボードの「投稿の作成」で「次の投稿枠で予約」を選ぶ。
- 「予約一覧」の各行のボタンを押す。
- CLI で `schedule add`、`schedule list`、`schedule delete` を使う。

## Driving it with agent-browser

Preconditions: [ログイン](login.md) 済み。予約が1件もない。

- **予約する。** 一覧に2件並び、まだ投稿されない。

```bash
agent-browser open "$URL/"
agent-browser wait 'input[name=sns-target]'
agent-browser fill '#post-text' '検証予約 画面'
agent-browser click 'input[name=schedule-type][value=next]'
agent-browser click '#post-btn'
agent-browser wait '#schedules-list li'
test "$(agent-browser get count '#schedules-list li')" = 2
test "$(grep -c '検証予約 画面' "$E/sns.jsonl")" = 0
```

- **今すぐ投稿。** 1件目だけが投稿され、状態が変わる。

```bash
agent-browser click '#schedules-list li:first-child [data-action="post-now"]'
agent-browser dialog accept
agent-browser wait '#schedules-list li:first-child .badge[data-kind=posted]'
test "$(grep -c '検証予約 画面' "$E/sns.jsonl")" = 1
agent-browser screenshot "$E/schedule-posted.png"
```

- **削除。** 2件目が消え、投稿されない。

```bash
agent-browser scrollintoview '#schedules-list li:last-child [data-action="delete"]'
agent-browser click '#schedules-list li:last-child [data-action="delete"]'
agent-browser dialog accept
agent-browser wait --text '予約を削除しました'
test "$(agent-browser get count '#schedules-list li')" = 1
test "$(grep -c '検証予約 画面' "$E/sns.jsonl")" = 1
```

- **自動投稿。** 過去の時刻で予約を足し、サーバーが投稿するのを待つ。

```bash
node $V cli "$RUN" schedule add --text '検証予約 自動' --at '2027-01-01T09:00:00+09:00' --sns stub-mastodon
for _ in $(seq 40); do grep -q '検証予約 自動' "$E/sns.jsonl" && break; sleep 1; done
sleep 1
test "$(grep -c '検証予約 自動' "$E/sns.jsonl")" = 1
node $V cli "$RUN" schedule list | tee "$E/schedule-list.txt" | grep '検証予約 自動' | grep '投稿済み'
```

## Gotchas

- 一覧は内側でスクロールする。隠れた行のボタンは `scrollintoview` してから押す。
- サーバーは30秒ごとに予約を確かめる。待ち時間は40秒を見込む。
- 投稿枠の直前に予約すると、操作中に自動投稿されることがある。8:55、11:55、17:55 の前後を避ける。
- 投稿から24時間を過ぎた投稿済みの予約は自動で消える。
- 2027-01-02 時点では、`run --dry-run` が期限の来た予約を、投稿しないまま「投稿済み」に変える。ドライランのあとの予約の状態は、投稿した証拠にならない。
