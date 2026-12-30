# このディレクトリは?

このディレクトリ（プロジェクト）は、Rust (edition 2024) 製の `blog-autopost-rs` です。旧 Python 版はタグ `python-final` に凍結されており、`main` は Rust 版のみを対象とします。

主な役割は次の2つです。

1. 設定したブログ記事の更新を RSS/Atom フィードから取得し、新着記事を各種 SNS（X、Bluesky、Misskey、Mastodon、Facebookページ、Threads）へ自動投稿すること
2. Web UI・CLI・MCP サーバを用いて、即時投稿や予約投稿を管理すること

## 使い方

主要な操作は `justfile` にまとめてあります。

- `just blog-check`: ブログ更新チェックと自動投稿（`cargo run -- run`）
- `just post-text MESSAGE`: 引数で与えた MESSAGE を各種 SNS へ直接投稿
- `just touch-rss-posted`: RSS 情報を取得し、すべて投稿済み（既読）にする
- `just run-web`: Web UI / API / MCP サーバを起動（既定ポート 8080）
- `just test` / `just cov-check`: テスト実行とカバレッジ閾値検査（CI と同じ判定）

その他の使い方は `just help` で確認してください。

## 設定ファイル

設定ファイルは `config.yml` に YAML 形式で記述します（既存の `config.yml` は勝手に編集・汚染しないこと）。
雛形は `config.yml.template` にあります。設定項目を追加・削除する際は、テンプレートとドキュメントも合わせて更新してください。

- `README.md`
- `docs/` ディレクトリ以下の各ファイル
- `CLAUDE.md`

## 注意事項

- 応答は必ず日本語で行うこと
- コード内のコメントも日本語ベースで行うこと
- コミットメッセージも日本語で行うこと
- 作業の際は必ずブランチを切って行うこと（`main` へのマージは確認を得てから）
- 1トピック1コミットを意識し、各コミットが必要なら cherry-pick できるレベルにすること
- TDD を意識し、実装と合わせてユニットテストを整備すること
- 公開 API・構造体・トレイトには doc comment (`///`) を必ず記述すること
- コミット前には必ず以下の検査を通すこと
  - `cargo fmt --all -- --check`
  - `cargo clippy --all-targets --all-features -- -D warnings`
  - `cargo test --all`（終了時に `just cov-check`）
- テストは外部ネットワークへ接続しないこと
  - HTTP を伴う処理は `wiremock` でモックし、`MockServer::uri()` を注入すること
  - テストデータのドメインには RFC 2606 予約ドメイン（`example.com` / `example.org` / `example.net`）を使うこと
- テストは `data/` 配下の実ファイルを汚さないこと（`tempfile` の一時ディレクトリを使うこと）
- コードカバレッジの下限は `coverage-threshold.txt`（現在 `89`）で管理し、CI が `--fail-under-regions` で判定します
  - **閾値は引き下げないこと**（テスト追加で上回ったら同じ PR 内で引き上げるラチェット方式）
  - 新規コードは 90% 以上を目指すこと
- Serena MCP / Context7 MCP が使える場合は積極的に活用すること
