---
name: verify-blog-autopost
description: Blog AutoPost の Web UI と CLI を、実際の SNS へ投稿せずに本物のバイナリで動かして確かめる。投稿・予約・フィード確認・ログインに関わる変更の動作確認、不具合の再現、画面の証拠取得で使う。
---

# Blog AutoPost の動作確認

本物のバイナリを、偽の SNS だけにつながる隔離環境で動かす。主な対象は Web UI、次に CLI。

## 守ること

- アプリは必ず `verify.mjs` 経由で動かす。`cargo run`、`just run-web`、`just post-text`、`just blog-check` は使わない。リポジトリ直下の `config.yml` には本物の認証情報があり、`serve` は期限の来た予約を30秒ごとに実際に投稿する。
- `--dry-run` を安全策とみなさない。`serve` と `post` には無い。
- `doctor` が1つでも `NG` を出したら、その環境では何も操作せず `down` する。
- 利用者が起動したインスタンスは操作しない。
- Web UI は同じネットワークの他の端末からも見える（アプリが `0.0.0.0` で待ち受けるため）。パスワードは起動ごとに乱数で作る。終わったら必ず `down` する。

隔離は3重になっている。設定には偽 SNS しか書かない。アプリは使い捨てのディレクトリで動き、そこの `data/` だけを使う。さらに macOS の `sandbox-exec` が、偽 SNS のポート以外への通信、検証用以外の `config.yml` の読み取り、リポジトリへの書き込みを拒否する。

## 起動

必要なもの: macOS、Rust、Node.js、`agent-browser`。リポジトリ直下で実行する。

```bash
V=.claude/skills/verify-blog-autopost/scripts/verify.mjs
node $V up
```

ビルドと起動が終わると `RUN=...` と `URL=...` を表示する。ログイン画面が応答した時点で準備完了。シェルの変数は呼び出しをまたいで残らないことがあるため、以降の各ブロックの前に次を実行する。

```bash
V=.claude/skills/verify-blog-autopost/scripts/verify.mjs
RUN=<up が表示した値>
URL=<up が表示した値>
E=$RUN/evidence
export AGENT_BROWSER_SESSION=$(basename "$RUN") AGENT_BROWSER_ALLOWED_DOMAINS=127.0.0.1
```

ポートとディレクトリは起動ごとに変わるため、複数を同時に動かせる。

## 点検

```bash
node $V doctor "$RUN"
```

プロセス、ポートの持ち主、ログイン画面、隔離が効いていることを確かめる。操作の前と、様子がおかしいときに実行する。

## 操作

- 画面: `agent-browser` を使う。`features/` にある要素 ID と `data-action` で指定する。
- CLI: `node $V cli "$RUN" <引数>`。例: `node $V cli "$RUN" schedule list`。

機能ごとの手順は [features/README.md](features/README.md) にある。画面の操作は先に [ログイン](features/login.md) が必要。

## 証拠

`$RUN/evidence/` に残す。

- `sns.jsonl`: 偽 SNS が受け取った投稿。時刻、パス、応答の状態、本文。
- `app.log`: アプリの出力。
- 画面の画像: `agent-browser screenshot $E/<名前>.png`。

証明の基準:

- 投稿したことは、画面の「投稿しました」ではなく `sns.jsonl` の記録で示す。投稿しないことは、行数が増えないことで示す。
- 操作と結果の両方を残す。
- API を直接呼んだ結果を、画面の確認とは報告しない。
- 確かめていない経路は、確かめていないと書く。

## この環境では確かめられないこと

- X、Bluesky、Facebook、Threads への投稿。接続先がコードに固定されていて偽 SNS へ向けられない。`tests` の wiremock を使ったテストで見る。
- 各 SNS の本物の応答や制限。
- GitHub への更新確認。遮断されるため `app.log` に `Version check failed (continuing)` が必ず出る。異常ではない。
- `mcp install` と `mcp uninstall`。他のツールの設定を書き換えるため、ここでは実行しない。

## 片付け

```bash
agent-browser close
node $V down "$RUN"
```

この検証で起動したプロセスだけを止め、設定・パスワード・データを消す。`evidence/` は残り、その場所を表示する。
