# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

このファイルを参照するときは、グラウンドルールとして ~/.claude/CLAUDE.md を参照してください。
ワークスペースなど隔離空間で作業しているために読み込めない場合は、利用者にその旨をお知らせください。読めそうな場所に持ち込むよう努力します。

## やりとりをする言語について

このファイルを参照できる場所にある環境では、日本語での会話を原則としてください。
ただ、プログラミング上で発生するエラーメッセージなどは英語のままで表記し、かっこ付けで日本語訳を付けるようにしてください。


## プロジェクト概要

Blog AutoPost は、ブログのRSS/Atomフィードを監視し、新しい記事が投稿された際に各種SNS（X、Bluesky、Misskey、Mastodon、Facebookページ、Threads）へ自動投稿するツールです。CLIに加えてWeb UIも備えており、手動投稿と予約投稿を管理できます。

実装言語は Rust (edition 2024)、クレート名は `blog-autopost-rs` です。旧Python実装はタグ `python-final` に凍結されており、`main` はRust版のみを対象とします。

## 開発環境とコマンド

`justfile` に主要な操作をまとめてあります。`just help` で一覧を表示できます。

### セットアップ
```bash
just sync  # cargo fetch による依存関係の取得
```

### 実行コマンド
```bash
# デーモンとして起動しスケジュール実行
cargo run -- run

# ドライラン（実際の投稿とデータ保存を行わない）
just dry-run

# デバッグ情報付きドライラン
just debug-dry-run

# フィードを一度だけチェックして投稿
cargo run -- check

# 投稿先SNSを限定（'-名前'で除外、'all'で全件）
cargo run -- check --sns bluesky

# テキストの手動投稿
just post-text 'テキスト内容'

# Web UIの起動（既定ポート 8080）
just run-web

# 予約投稿の管理
cargo run -- schedule list
cargo run -- schedule add --text 'テキスト' --at '2026-08-01T12:00:00+09:00'

# 全フィードを既読にする
just touch-rss-posted

# カスタム設定ファイル使用
cargo run -- --config custom_config.yml run
```

### テスト実行
```bash
# 全テスト実行
just test          # cargo test

# カバレッジのサマリ表示
just cov           # cargo llvm-cov --summary-only

# カバレッジ付きテスト（HTMLレポート生成）
just test-cov      # cargo llvm-cov --html

# カバレッジ閾値の検査（CIと同じ判定）
just cov-check

# 特定テストのみ実行
cargo test article::store

# Web UI の単体・静的契約テスト（Node 標準テストランナー、外部 npm 依存なし）
node --test tests/ui/*.test.mjs
```

### リリースビルド
```bash
just build-x86  # x86_64 Linux (musl/静的リンク) 向け。要 cross + Docker
just dist       # 配布用tar.gz作成（バイナリ + static/ + 設定テンプレート）
```

## アーキテクチャ概要

### エントリポイント
- `src/main.rs` - 起動処理
- `src/cli.rs` - clap によるCLI定義（サブコマンド: `run` / `check` / `post` / `touch` / `serve` / `schedule` / `mcp`）
- `src/commands.rs`, `src/commands/` - 各サブコマンドの実処理（MCP クライアント登録の `mcp_setup.rs` を含む）
- `src/runner.rs` - フィードチェックから投稿までの一連の流れ
- `src/version_check.rs` - 最新リリースの更新確認

### コアモジュール
**`src/article/`** - 記事の取得と永続化
- `feed_fetcher.rs` - feed-rs によるRSS/Atomの取得と解析
- `image_extractor.rs` - og:image 等からのアイキャッチ抽出
- `store.rs` - `JsonArticleStore`（JSONファイルへの永続化、既投稿記事の追跡）
- `traits.rs` - `ArticleStore` トレイト

**`src/sns/`** - SNS投稿
- `traits.rs` - `SnsClient` トレイト（`post()`, `max_characters()`, `url_char_weight()`, `embeds_link_separately()`）
- `x.rs` / `bluesky.rs` / `misskey.rs` / `mastodon.rs` / `facebook.rs` / `threads.rs` - 各SNSの実装

**`src/scheduled/`** - 予約投稿
- `models.rs` - `ScheduledPost`
- `store.rs` - `JsonScheduledPostStore`（Mutexとロック専用ファイル＋原子的書き込みによる排他制御）
- `executor.rs` - 予約投稿の実行
- `compat.rs` - 日時パース・ステータス正規化などの互換処理

**`src/text/`** - 投稿テキストの生成
- `optimizer.rs` - SNSごとの文字数制限に合わせた最適化
- `tags.rs` - タグ抽出（YouTube概要欄など）

**`src/timing.rs`** - 投稿タイミングの算出（複数タイミング設定に対応）

**`src/web/`** - Web UI と API / MCP サーバ
- `mod.rs` / `routes.rs` - axum によるHTTPサーバとAPI
- `session.rs` / `session_store.rs` - セッション管理と `data/sessions.json` への原子的永続化（Unix 権限 600）
- `ratelimit.rs` - ログイン試行のレート制限
- `media.rs` - 添付メディアのパス・形式・サイズ検証
- `mcp/` - MCP サーバ（Streamable HTTP と旧 HTTP+SSE、`protocol.rs` / `tools.rs` / `auth.rs`）
- UI本体は `static/` 直下の11ファイル (`index.html`, `login.html`, `theme.css`, `dashboard.css`, `theme.js`, `core.js`, `ui.js`, `app.js`, `compose.js`, `schedules.js`, `edit.js`) で構成します。Tailwind Play CDN と DaisyUI などの外部CDNは使いません。
  - 配信経路は `src/web/mod.rs` の `fallback_service(ServeDir::new("static").append_index_html_on_directories(true))`
  - ログイン画面は `src/web/routes.rs` が `static/login.html` を直接読み込む
  - `static/` は `just dist` の配布物にも含まれる
  - UI用の公開パスは `/login`, `/theme.js`, `/theme.css` の3件です。厳格CSP (`default-src 'self'`、`script-src 'self'`、`style-src 'self'`、`img-src 'self' blob:` など) に従い、インラインコードや外部CDNを追加しません。

**`src/config.rs`** - `config.yml` の読み込み（serde_yaml）
**`src/image_resizer.rs`** - 添付画像のリサイズ

### データ管理
- 記事データ: 既定 `data/articles.json` - 既投稿記事の追跡用
- 予約投稿: `data/scheduled_posts.json` - JSONファイルへ永続化
- ログインセッション: `data/sessions.json` - セッションの永続化（Unix 権限 600）
- 設定: `config.yml` - SNS認証情報とフィード設定

## 重要な設計パターン

### トレイトによるSNS抽象化
Python版のプラグイン動的読み込みは廃止され、`SnsClient` トレイトによる静的な抽象化になっています。新しいSNSを追加する場合は `src/sns/` にモジュールを作り `SnsClient` を実装し、`src/sns/mod.rs` に登録します。

### 記事の重複排除
`ArticleStore` が前回実行時の記事リストと最新記事を比較し、新着記事のみを抽出します。初回実行時はすべての記事が検出されるため、`--dry-run` での事前確認を推奨します。

### 文字数制限の扱い
X と Mastodon はURLを実長に関わらず23文字として数えるため、`url_char_weight()` を override して吸収しています。また、Bluesky / Facebook / Threads は `link` を本文と別枠で添付できるため、`embeds_link_separately()` が `true` を返し、事前文字数検査でも別枠として扱います。

### エラーハンドリング
各SNSへの投稿エラーは個別にキャッチされ、他のSNSへの投稿継続を保証します。エラー型は anyhow を使用します。

## Active Specifications

`.kiro/specs/` 配下で管理しています。

| spec | 状態 |
|---|---|
| `scheduled-post-timing-extension` | 完了 - 各SNSの投稿タイミング設定を複数化し予約投稿機能を拡張 |
| `unified-post-form-ui` | 完了 - すぐに投稿・時間指定予約・次のタイミング投稿を1つのフォームに統合 |
| `responsive-design-layout` | 実装済み - 広い画面(1024px以上)で左に投稿フォーム、右に予約一覧の2カラム表示 (#78) |
| `ui-ux-improvement` | 実装済み - DADS準拠の配色・操作性、予約一覧のリスト化、厳格CSPに対応 |
| `dark-mode-system-integration` | 完了 - システム連動に加え、手動切替UI(自動/ライト/ダーク)を実装 (#58) |
| `reserved-post-sns-selection-fix` | 完了 - 編集モーダルのSNS一覧を /api/config 由来へ変更し修正 (#57) |
| `test-coverage-improvement` | 完了 - カバレッジ80%達成(42.06% → 80.76%)。以降は閾値80での維持が目的 (#59 #61 #62 #63) |
| `mcp-server-enhancement` | 完了 - MCP専用APIキーの分離、セッション強化、メディアパス検証、toolギャップ解消、テストとドキュメント整備 (#92) |

## 注意事項

- 設定ファイル`config.yml`はテンプレート（`config.yml.template`）からコピーして作成
- APIキーなどの秘密情報はgitに含めないよう注意
- 応答は日本語で必ず行うこと
- MCPとしてのSerena, Context7の利用を積極的に行うこと
- TDD(テスト開発駆動)を常に意識し、実装前にテストコードを作製して実装をはっきりさせること
- テストファーストとする
- テストは外部ネットワークへ接続しないこと
    - HTTPを伴う処理は `wiremock` でモックし、`MockServer::uri()` を注入する
    - テストデータのURLやドメインには RFC 2606 の予約ドメインを使うこと
      - `example.com` / `example.org` / `example.net` およびそのサブドメイン
      - 例: `https://mstdn.example.com`, `https://blog.example.com/feed.xml`
      - **実在するドメインを書かない**。`mstdn.jp` や `misskey.io` のような実際の
        サービス名を使うと、設定ミスで本当に接続してしまった場合に迷惑をかける
- テストは `data/` 配下の実ファイルを汚さないこと
    - ファイルを扱う処理は `tempfile` の一時ディレクトリを使う
- 1トピック1コミットとする(cherry-pick可能なレベル)
- コミットメッセージも日本語で行うこと
- 公開API・構造体・トレイトには doc comment (`///`) を必ず記述すること
- コードカバレッジは全体で80%以上の維持を目標とし、新規コードは90%以上を目指すこと
    - カバレッジ対応はタスク内のサブタスク時は不要、タスク終了時にまとめてチェックする
    - 下限は `coverage-threshold.txt` で管理し、CIが判定する
    - **閾値は引き下げてはならない**。テスト追加で上回ったら同じPR内で引き上げる(ラチェット方式)
    - 引き上げ後の値は実測値から2ポイント引いた値を目安とする
    - 当初の目標80%は到達済み。現在の閾値は89。以降は維持が目的であり、閾値を機械的に上げ続ける必要はない
      - 実測が閾値を5ポイント以上上回った状態が続くなら引き上げを検討する
    - CIが閾値割れで失敗したら、閾値を下げるのではなくテストを追加して対応する
      - どうしても難しい場合は、理由をPRに明記した上で相談すること
- コミットの際は `cargo fmt` と `cargo clippy` による検査を行うこと
- 微小な修正でなければ必ずブランチを切って作業を行うこと、mainへのマージは勝手に行わず勝手に問い合わせること(PRにする場合もありえます)

