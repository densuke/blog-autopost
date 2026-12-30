# Threads API 設定手順

blog-autopost から Threads へ投稿するための設定手順です。

前提は Threads アカウントだけです。Instagram のビジネス／クリエイターアカウントは要りません。自分のアカウントへ投稿するだけなら、Meta アプリの審査も要りません。開発モードのアプリに自分のアカウントを Threads テスターとして追加し、Threads 側で招待を承認すれば使えます。

## 1. Meta アプリを作る

1. [Meta for Developers](https://developers.facebook.com/) で「My Apps」から「Create App」を選ぶ
2. ユースケースで「Access the Threads API」を選ぶ
3. ビジネスポートフォリオは接続しなくてよい
4. アプリを作成する

## 2. 権限を付ける

アプリの「ユースケース」から「Access the Threads API」を開き、権限に次の2つが入っていることを確認します。

- `threads_basic`
- `threads_content_publish`

## 3. 自分を Threads テスターにする

1. アプリの「アプリの役割」から「人を追加」を選び、「Threads Tester」で自分の Threads アカウントを追加する
2. Threads 側で招待を承認する。Threads の「設定」→「アカウント」→「ウェブサイトの権限」→「招待」から承認する

この承認を忘れると、トークン生成や投稿で権限エラーになります。

## 4. トークンを取る

Graph API Explorer を開き、右上の接続先を Facebook から `threads.net` へ切り替え、アプリに作成したアプリを選んで「Generate Threads Access Token」を押します。許可画面で自分の Threads アカウントを選びます。

ここで取れるのは1時間だけ有効な短期トークンです。続けて長期トークン（60日）へ交換します。交換には Threads 用のアプリシークレットを使います。アプリの「アプリの設定」→「ベーシック」にある Threads App Secret です。通常の App Secret とは別物なので注意してください。

```bash
curl -G "https://graph.threads.net/access_token" \
  --data-urlencode "grant_type=th_exchange_token" \
  --data-urlencode "client_secret=<Threads App Secret>" \
  --data-urlencode "access_token=<短期トークン>"
```

応答の `access_token` が長期トークンです。

## 5. ユーザーIDを取る

長期トークンで次を呼ぶと、自分の Threads ユーザーIDが返ります。

```bash
curl -H "Authorization: Bearer <長期トークン>" \
  "https://graph.threads.net/v1.0/me?fields=id,username"
```

## 6. config.yml に書く

```yaml
sns:
  - type: threads
    name: "threads-main"
    user_id: "<Threads ユーザーID>"
    access_token: "<長期トークン>"
```

## 7. 動作確認

```bash
blog-autopost-rs --list-sns
```

Threads が投稿先に出ることを確認してから、テスト投稿を1本出します。

## トークンの更新

長期トークンは60日で切れます。発行から24時間たっていれば、期限前に更新できます。

```bash
curl -G "https://graph.threads.net/refresh_access_token" \
  --data-urlencode "grant_type=th_refresh_token" \
  --data-urlencode "access_token=<長期トークン>"
```

応答の新しい `access_token` で `config.yml` を差し替えます。切れてからでは更新できないので、期限前に行ってください。

## 制限

- 本文は500文字まで
- API 経由の投稿は24時間で250件まで
- 画像は公開URLのものだけ添付できる。ローカルファイルは添付できないため、本文のみ投稿になる
- リンクは本文に含めるか、`link_url` 指定時にリンクカードとして付く

## うまくいかないとき

- 権限エラーが出る: `threads_content_publish` が付いているか、Threads 側でテスター招待を承認したかを確認する
- トークンが無効と言われる: 短期トークンのまま使っていないか、60日を過ぎていないかを確認する
- ユーザーIDが取れない: Graph API Explorer の接続先が `threads.net` になっているかを確認する

参考: [Threads API ドキュメント](https://developers.facebook.com/docs/threads)
