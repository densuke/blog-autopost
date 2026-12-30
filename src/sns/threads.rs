use async_trait::async_trait;
use reqwest::{Client, header};
use std::time::Duration;

use super::models::{PostContent, PostResult};
use super::traits::SnsClient;

/// Threadsへの投稿クライアント。
///
/// Threads API (`graph.threads.net/v1.0`) の2段階投稿を使う。
/// 1. `POST /{user_id}/threads` でコンテナを作る
/// 2. コンテナの status が FINISHED になるのを待つ
/// 3. `POST /{user_id}/threads_publish` で公開する
///
/// 必要な権限は `threads_basic` と `threads_content_publish`。
/// 自分のアカウントだけなら、開発モードのMetaアプリに
/// Threadsテスターとして自分を追加し、Threads側で招待を承認すれば使える。
/// 長期トークンは60日で切れるため、期限前に
/// `GET /refresh_access_token?grant_type=th_refresh_token` で更新する。
pub struct ThreadsClient {
    client: Client,
    base_url: String,
    user_id: String,
    access_token: String,
    account_name: String,
    poll_attempts: usize,
    poll_interval: Duration,
}

impl ThreadsClient {
    /// ThreadsユーザーID（数値ID）と長期アクセストークンで作る。
    pub fn new(
        user_id: String,
        access_token: String,
        account_name: String,
    ) -> anyhow::Result<Self> {
        Self::with_base_url(
            "https://graph.threads.net/v1.0".to_string(),
            user_id,
            access_token,
            account_name,
        )
    }

    fn with_base_url(
        base_url: String,
        user_id: String,
        access_token: String,
        account_name: String,
    ) -> anyhow::Result<Self> {
        if user_id.trim().is_empty() {
            anyhow::bail!("Threads user_id が空です");
        }
        if access_token.trim().is_empty() {
            anyhow::bail!("Threads access_token が空です");
        }
        Ok(Self {
            client: Client::new(),
            base_url: base_url.trim_end_matches('/').to_string(),
            user_id,
            access_token,
            account_name,
            // Metaは公開前に約30秒待つことを勧めている。
            // 固定で眠る代わりに status を確認し、最大約1分待つ。
            poll_attempts: 12,
            poll_interval: Duration::from_secs(5),
        })
    }

    /// APIのエラー応答を、トークンを含まない読みやすい文にする。
    fn describe_error(status: reqwest::StatusCode, body: &str) -> String {
        let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
        let err = parsed.as_ref().and_then(|v| v.get("error"));
        let code = err.and_then(|e| e.get("code")).and_then(|c| c.as_i64());
        let message = err
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("詳細不明");
        let hint = match code {
            Some(190) => {
                "（アクセストークンの期限切れ、または無効です。長期トークンは60日で切れます。再取得または更新してください）"
            }
            Some(10) | Some(200..=299) => {
                "（権限不足です。threads_basic / threads_content_publish の許可と、Threadsテスター招待の承認を確認してください）"
            }
            _ => "",
        };
        format!(
            "Threads投稿に失敗しました: HTTP {} code={} {}{}",
            status.as_u16(),
            code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
            message,
            hint
        )
    }

    /// フォームをPOSTし、成功時は応答JSON、失敗時は読みやすいエラーを返す。
    async fn post_form(
        &self,
        path: &str,
        form: Vec<(String, String)>,
    ) -> Result<serde_json::Value, String> {
        let url = format!("{}/{}", self.base_url, path);
        let response = self
            .client
            .post(&url)
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.access_token),
            )
            .form(&form)
            .send()
            .await
            .map_err(|e| format!("Threads投稿に失敗しました: {}", e))?;
        let status = response.status();
        let body = response
            .text()
            .await
            .map_err(|e| format!("Threads投稿に失敗しました: {}", e))?;
        if status.is_success() {
            serde_json::from_str(&body)
                .map_err(|_| "Threads APIの応答を解釈できませんでした".to_string())
        } else {
            Err(Self::describe_error(status, &body))
        }
    }

    fn id_of(value: &serde_json::Value) -> Option<String> {
        value
            .get("id")
            .and_then(|id| id.as_str().map(|s| s.to_string()))
    }

    /// コンテナの処理完了を待つ。ERROR / EXPIRED は失敗として返す。
    async fn wait_until_finished(&self, container_id: &str) -> Result<(), String> {
        for attempt in 0..self.poll_attempts {
            if attempt > 0 {
                tokio::time::sleep(self.poll_interval).await;
            }
            let url = format!(
                "{}/{}?fields=status,error_message",
                self.base_url, container_id
            );
            let response = self
                .client
                .get(&url)
                .header(
                    header::AUTHORIZATION,
                    format!("Bearer {}", self.access_token),
                )
                .send()
                .await
                .map_err(|e| format!("Threads投稿に失敗しました: {}", e))?;
            let status = response.status();
            let body = response
                .text()
                .await
                .map_err(|e| format!("Threads投稿に失敗しました: {}", e))?;
            if !status.is_success() {
                return Err(Self::describe_error(status, &body));
            }
            let value: serde_json::Value = serde_json::from_str(&body)
                .map_err(|_| "Threads APIの応答を解釈できませんでした".to_string())?;
            match value.get("status").and_then(|s| s.as_str()) {
                Some("FINISHED") | Some("PUBLISHED") => return Ok(()),
                Some("ERROR") => {
                    let detail = value
                        .get("error_message")
                        .and_then(|m| m.as_str())
                        .unwrap_or("詳細不明");
                    return Err(format!(
                        "Threads投稿に失敗しました: コンテナの処理でエラーになりました ({})",
                        detail
                    ));
                }
                Some("EXPIRED") => {
                    return Err(
                        "Threads投稿に失敗しました: コンテナの有効期限が切れています".to_string(),
                    );
                }
                _ => continue,
            }
        }
        Err("Threads投稿に失敗しました: コンテナの処理が時間内に終わりませんでした".to_string())
    }

    async fn create_and_publish(&self, form: Vec<(String, String)>) -> anyhow::Result<PostResult> {
        let container = match self
            .post_form(&format!("{}/threads", self.user_id), form)
            .await
        {
            Ok(v) => v,
            Err(e) => {
                return Ok(PostResult {
                    success: false,
                    post_id: None,
                    error_message: Some(e),
                });
            }
        };
        let Some(container_id) = Self::id_of(&container) else {
            return Ok(PostResult {
                success: false,
                post_id: None,
                error_message: Some(
                    "Threads投稿に失敗しました: コンテナ作成でidが返りませんでした".to_string(),
                ),
            });
        };

        if let Err(e) = self.wait_until_finished(&container_id).await {
            return Ok(PostResult {
                success: false,
                post_id: None,
                error_message: Some(e),
            });
        }

        match self
            .post_form(
                &format!("{}/threads_publish", self.user_id),
                vec![("creation_id".to_string(), container_id)],
            )
            .await
        {
            Ok(v) => Ok(PostResult {
                success: true,
                post_id: Self::id_of(&v),
                error_message: None,
            }),
            Err(e) => Ok(PostResult {
                success: false,
                post_id: None,
                error_message: Some(e),
            }),
        }
    }
}

#[async_trait]
impl SnsClient for ThreadsClient {
    fn name(&self) -> &str {
        "threads"
    }

    fn account_name(&self) -> &str {
        &self.account_name
    }

    async fn post(&self, content: &PostContent) -> anyhow::Result<PostResult> {
        // Threads APIはローカルファイルを受け取れない。公開URLの画像だけ使える。
        if content
            .media_paths
            .as_ref()
            .is_some_and(|paths| !paths.is_empty())
        {
            println!("Warning: Threadsはローカル画像を添付できないため、本文のみ投稿します");
        }

        let post_text = content.format_text_with_ai_note(&content.text);

        if let Some(image_url) = &content.image_url {
            let mut form = vec![
                ("media_type".to_string(), "IMAGE".to_string()),
                ("image_url".to_string(), image_url.clone()),
                ("text".to_string(), post_text.clone()),
            ];
            if content.ai_generated {
                // Threads API はコンテナ作成時のみ is_made_with_ai を受け付ける。
                form.push(("is_made_with_ai".to_string(), "true".to_string()));
            }
            let result = self.create_and_publish(form).await?;
            if result.success {
                return Ok(result);
            }
            // og:imageが取得できないだけで記事投稿全体を失敗させない。
            println!(
                "Warning: Threads画像投稿に失敗したため、テキスト投稿へ切り替えます: {}",
                result.error_message.as_deref().unwrap_or("")
            );
        }

        let mut form = vec![
            ("media_type".to_string(), "TEXT".to_string()),
            ("text".to_string(), post_text),
        ];
        if content.ai_generated {
            form.push(("is_made_with_ai".to_string(), "true".to_string()));
        }
        // リンクが明示され、本文に含まれていない場合だけリンクカードとして付ける。
        if let Some(link_url) = &content.link_url
            && !content.text.contains(link_url.as_str())
        {
            form.push(("link_attachment".to_string(), link_url.clone()));
        }
        self.create_and_publish(form).await
    }

    fn max_characters(&self) -> usize {
        500
    }

    fn embeds_link_separately(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{body_string_contains, header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client_for(server: &MockServer) -> ThreadsClient {
        let mut client = ThreadsClient::with_base_url(
            server.uri(),
            "12345".to_string(),
            "test-token".to_string(),
            "threads-main".to_string(),
        )
        .unwrap();
        client.poll_interval = Duration::from_millis(1);
        client
    }

    fn text_content() -> PostContent {
        PostContent {
            text: "hello threads".to_string(),
            ..Default::default()
        }
    }

    async fn mount_happy_path(server: &MockServer) {
        Mock::given(method("POST"))
            .and(path("/12345/threads"))
            .and(header("authorization", "Bearer test-token"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "container1"})),
            )
            .mount(server)
            .await;
        Mock::given(method("GET"))
            .and(path("/container1"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "FINISHED"})),
            )
            .mount(server)
            .await;
        Mock::given(method("POST"))
            .and(path("/12345/threads_publish"))
            .and(body_string_contains("creation_id=container1"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "post1"})),
            )
            .mount(server)
            .await;
    }

    #[test]
    fn 空の設定では作れない() {
        assert!(ThreadsClient::new("".into(), "t".into(), "n".into()).is_err());
        assert!(ThreadsClient::new("1".into(), "".into(), "n".into()).is_err());
    }

    #[tokio::test]
    async fn テキスト投稿はコンテナ作成から公開まで進む() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;

        let result = client_for(&server).post(&text_content()).await.unwrap();

        assert!(result.success);
        assert_eq!(result.post_id.as_deref(), Some("post1"));
    }

    #[tokio::test]
    async fn 画像urlがあれば画像コンテナを作る() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/12345/threads"))
            .and(body_string_contains("media_type=IMAGE"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "container1"})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/container1"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "FINISHED"})),
            )
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/12345/threads_publish"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "post1"})),
            )
            .mount(&server)
            .await;

        let content = PostContent {
            text: "with image".to_string(),
            image_url: Some("https://example.com/a.png".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.unwrap();

        assert!(result.success);
    }

    #[tokio::test]
    async fn 処理中なら完了まで待つ() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/12345/threads"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "container1"})),
            )
            .mount(&server)
            .await;
        // 1回目はIN_PROGRESS、2回目でFINISHED
        Mock::given(method("GET"))
            .and(path("/container1"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"status": "IN_PROGRESS"})),
            )
            .up_to_n_times(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/container1"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"status": "FINISHED"})),
            )
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/12345/threads_publish"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "post1"})),
            )
            .mount(&server)
            .await;

        let result = client_for(&server).post(&text_content()).await.unwrap();

        assert!(result.success);
    }

    #[tokio::test]
    async fn トークン期限切れは再取得を促す() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/12345/threads"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": {"code": 190, "message": "Invalid OAuth access token"}
            })))
            .mount(&server)
            .await;

        let result = client_for(&server).post(&text_content()).await.unwrap();

        assert!(!result.success);
        let message = result.error_message.unwrap();
        assert!(message.contains("60日"), "{}", message);
        assert!(!message.contains("test-token"), "{}", message);
    }

    #[tokio::test]
    async fn コンテナのエラーは失敗として返る() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/12345/threads"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "container1"})),
            )
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/container1"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({
                "status": "ERROR", "error_message": "FAILED_DOWNLOADING_IMAGE"
            })))
            .mount(&server)
            .await;

        let result = client_for(&server).post(&text_content()).await.unwrap();

        assert!(!result.success);
        assert!(
            result
                .error_message
                .unwrap()
                .contains("FAILED_DOWNLOADING_IMAGE")
        );
    }

    /// application/x-www-form-urlencoded 形式のボディをキー・値ペアへ展開する。
    fn parse_form(body: &[u8]) -> std::collections::HashMap<String, String> {
        std::str::from_utf8(body)
            .expect("UTF-8であること")
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
                let decode = |s: &str| {
                    let plus_as_space = s.replace('+', " ");
                    urlencoding::decode(&plus_as_space)
                        .expect("デコード可能であること")
                        .into_owned()
                };
                (decode(k), decode(v))
            })
            .collect()
    }

    #[tokio::test]
    async fn ai生成テキスト投稿はコンテナ作成時にis_made_with_aiと注記を送る() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;

        let content = PostContent {
            text: "hello threads".to_string(),
            ai_generated: true,
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.unwrap();
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let container_req = requests
            .iter()
            .find(|r| r.url.path() == "/12345/threads")
            .expect("コンテナ作成リクエスト");
        let form = parse_form(&container_req.body);
        assert_eq!(
            form.get("is_made_with_ai").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            form.get("text").map(String::as_str),
            Some(
                format!(
                    "hello threads\n\n{}",
                    crate::sns::models::DEFAULT_AI_GENERATED_NOTE
                )
                .as_str()
            )
        );

        let publish_req = requests
            .iter()
            .find(|r| r.url.path() == "/12345/threads_publish")
            .expect("公開リクエスト");
        let publish_form = parse_form(&publish_req.body);
        assert!(
            !publish_form.contains_key("is_made_with_ai"),
            "threads_publish には付けない"
        );
    }

    #[tokio::test]
    async fn ai生成画像投稿は画像コンテナ作成時にis_made_with_aiと注記を送る() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;

        let content = PostContent {
            text: "with image".to_string(),
            image_url: Some("https://example.com/a.png".to_string()),
            ai_generated: true,
            ai_generated_note: Some("※ AI画像ポスト".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.unwrap();
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let container_req = requests
            .iter()
            .find(|r| r.url.path() == "/12345/threads")
            .expect("コンテナ作成リクエスト");
        let form = parse_form(&container_req.body);
        assert_eq!(form.get("media_type").map(String::as_str), Some("IMAGE"));
        assert_eq!(
            form.get("is_made_with_ai").map(String::as_str),
            Some("true")
        );
        assert_eq!(
            form.get("text").map(String::as_str),
            Some("with image\n\n※ AI画像ポスト")
        );
    }

    #[tokio::test]
    async fn ai生成フラグ無効時はis_made_with_aiと注記を送らない() {
        let server = MockServer::start().await;
        mount_happy_path(&server).await;

        let content = PostContent {
            text: "normal post".to_string(),
            ai_generated: false,
            ai_generated_note: Some("※ 付かないはず".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.unwrap();
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let container_req = requests
            .iter()
            .find(|r| r.url.path() == "/12345/threads")
            .expect("コンテナ作成リクエスト");
        let form = parse_form(&container_req.body);
        assert!(!form.contains_key("is_made_with_ai"));
        assert_eq!(form.get("text").map(String::as_str), Some("normal post"));
    }
}
