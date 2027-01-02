# フィードの確認

ブログのフィードを読み、まだ投稿していない記事だけを各 SNS に投稿する。

## Sub-features

- `feed-dry-run`: 投稿も保存もせず、内容だけを表示する。
- `feed-post`: 新着記事を投稿する。
- `feed-dedupe`: 一度投稿した記事は投稿しない。

## How to get to it (user POV)

- CLI で `check` または `check --dry-run` を実行する。

## Driving it with the CLI

Preconditions: この環境で `check` をまだ実行していない。

- **内容だけ表示。** 何も届かず、記事の記録もできない。

```bash
before=$(wc -l < "$E/sns.jsonl")
node $V cli "$RUN" check --dry-run | tee "$E/feed-dry-run.txt" | grep '検証記事1'
test "$(wc -l < "$E/sns.jsonl")" = "$before"
test ! -e "$RUN/data/articles.json"
```

- **投稿。** 2件の投稿先に1回ずつ届く。

```bash
node $V cli "$RUN" check > "$E/feed-post.txt"
test "$(grep -c '検証記事1' "$E/sns.jsonl")" = 2
```

- **重複の防止。** もう一度実行しても増えない。

```bash
node $V cli "$RUN" check | tee "$E/feed-dedupe.txt" | grep 'No new articles found'
test "$(grep -c '検証記事1' "$E/sns.jsonl")" = 2
```

## Gotchas

- 新しい記事を足すときは `$RUN/feed.xml` に `item` を追加する。`guid` と `link` も変える。
- 定期実行の `run` は毎分0秒に動き、終了しない。単発の確認には `check` を使う。
