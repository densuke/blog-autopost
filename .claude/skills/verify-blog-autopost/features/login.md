# ログイン

ログインしていない利用者をログイン画面へ送り、正しい認証情報でダッシュボードを開く。

## Sub-features

- `login-required`: 未ログインならログイン画面へ移る。
- `login-success`: ダッシュボードが開き、フィード名と投稿先が並ぶ。
- `login-failure`: 誤ったパスワードでは入れない。

## How to get to it (user POV)

- ブラウザで `$URL/` を開く。
- ブラウザで `$URL/login` を開く。

## Driving it with agent-browser

Preconditions: まだログインしていない。

- **認証の要求と失敗。** 誤ったパスワードを送る。ログイン画面に案内が出て、ダッシュボードは開かない。

```bash
agent-browser open "$URL/"
test "$(agent-browser get url)" = "$URL/login"
agent-browser fill '#username' verify
agent-browser fill '#password' wrong
agent-browser click 'button[type=submit]'
agent-browser wait .field-error
test "$(agent-browser get text .field-error)" = 'ユーザー名またはパスワードが違います'
test "$(agent-browser get url)" = "$URL/login"
```

- **成功。** 検証用のパスワードで入る。投稿先が2件並ぶ。

```bash
agent-browser open "$URL/login"
agent-browser fill '#username' verify
agent-browser fill '#password' "$(cat "$RUN/password")"
agent-browser click 'button[type=submit]'
agent-browser wait 'input[name=sns-target]'
test "$(agent-browser get text '#blog-name')" = verify-feed
test "$(agent-browser get count 'input[name=sns-target]')" = 2
agent-browser screenshot "$E/login.png"
```

## Gotchas

- 失敗は5回で制限がかかり、300秒のあいだ 429 になる。失敗の確認を繰り返したら `up` からやり直す。
- 初回のログインで、検証用の `config.yml` のパスワードがハッシュに書き換わる。入力には `$RUN/password` を使う。
