use async_trait::async_trait;
use reqwest::{Client, header};

use super::models::{PostContent, PostResult};
use super::traits::SnsClient;

/// Facebookページへの投稿クライアント。
///
/// Graph API の `/{page_id}/feed`（テキスト＋リンク）または
/// `/{page_id}/photos`（画像URL＋キャプション）へ、ページアクセストークンで投稿する。
/// 必要な権限は `pages_manage_posts` / `pages_read_engagement` / `pages_show_list`。
/// 自分のページだけなら開発モードのMetaアプリで審査なしに使える。
pub struct FacebookClient {
    client: Client,
    base_url: String,
    page_id: String,
    page_access_token: String,
    account_name: String,
}

impl FacebookClient {
    pub fn new(
        page_id: String,
        page_access_token: String,
        account_name: String,
    ) -> anyhow::Result<Self> {
        Self::with_base_url(
            "https://graph.facebook.com/v21.0".to_string(),
            page_id,
            page_access_token,
            account_name,
        )
    }

    fn with_base_url(
        base_url: String,
        page_id: String,
        page_access_token: String,
        account_name: String,
    ) -> anyhow::Result<Self> {
        if page_id.trim().is_empty() {
            anyhow::bail!("Facebook page_id が空です");
        }
        if page_access_token.trim().is_empty() {
            anyhow::bail!("Facebook page_access_token が空です");
        }
        Ok(Self {
            client: Client::new(),
            base_url: base_url.trim_end_matches('/').to_string(),
            page_id,
            page_access_token,
            account_name,
        })
    }

    /// Graph API のエラー応答を、トークンを含まない読みやすい文にする。
    fn describe_error(status: reqwest::StatusCode, body: &str) -> String {
        let parsed: Option<serde_json::Value> = serde_json::from_str(body).ok();
        let err = parsed.as_ref().and_then(|v| v.get("error"));
        let code = err.and_then(|e| e.get("code")).and_then(|c| c.as_i64());
        let message = err
            .and_then(|e| e.get("message"))
            .and_then(|m| m.as_str())
            .unwrap_or("詳細不明");
        let hint = match code {
            Some(190) => "（ページアクセストークンの期限切れ、または無効です。再取得してください）",
            Some(10) | Some(200) => {
                "（権限不足です。pages_manage_posts 等の許可とページの役割を確認してください）"
            }
            _ => "",
        };
        format!(
            "Facebook投稿に失敗しました: HTTP {} code={} {}{}",
            status.as_u16(),
            code.map(|c| c.to_string()).unwrap_or_else(|| "-".into()),
            message,
            hint
        )
    }

    async fn send_form(&self, path: &str, form: Vec<(&str, String)>) -> anyhow::Result<PostResult> {
        let url = format!("{}/{}/{}", self.base_url, self.page_id, path);
        let response = self
            .client
            .post(&url)
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.page_access_token),
            )
            .form(&form)
            .send()
            .await?;
        let status = response.status();
        let body = response.text().await?;
        if status.is_success() {
            let post_id = serde_json::from_str::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| {
                    v.get("post_id")
                        .or_else(|| v.get("id"))
                        .and_then(|id| id.as_str().map(|s| s.to_string()))
                });
            Ok(PostResult {
                success: true,
                post_id,
                error_message: None,
            })
        } else {
            Ok(PostResult {
                success: false,
                post_id: None,
                error_message: Some(Self::describe_error(status, &body)),
            })
        }
    }
}

#[async_trait]
impl SnsClient for FacebookClient {
    fn name(&self) -> &str {
        "facebook"
    }

    fn account_name(&self) -> &str {
        &self.account_name
    }

    async fn post(&self, content: &PostContent) -> anyhow::Result<PostResult> {
        // 画像URLがある場合は写真投稿にし、リンクはキャプション末尾へ付ける。
        if let Some(image_url) = &content.image_url {
            let mut caption = content.text.clone();
            if let Some(link_url) = &content.link_url {
                caption = format!("{}\n{}", caption, link_url);
            }
            return self
                .send_form(
                    "photos",
                    vec![("url", image_url.clone()), ("caption", caption)],
                )
                .await;
        }

        let mut form = vec![("message", content.text.clone())];
        if let Some(link_url) = &content.link_url {
            form.push(("link", link_url.clone()));
        }
        self.send_form("feed", form).await
    }

    fn max_characters(&self) -> usize {
        // Facebookの投稿本文の上限（概ね63,206文字）
        63_206
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wiremock::matchers::{header, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client_for(server: &MockServer) -> FacebookClient {
        FacebookClient::with_base_url(
            server.uri(),
            "1234567890".to_string(),
            "dummy_page_token".to_string(),
            "facebook-main".to_string(),
        )
        .expect("クライアントの生成に失敗")
    }

    #[tokio::test]
    async fn feedへmessageとlinkを投稿できる() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/feed"))
            .and(header("authorization", "Bearer dummy_page_token"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "1234567890_111"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let content = PostContent {
            text: "ブログを更新しました".to_string(),
            link_url: Some("https://example.com/post".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);
        assert_eq!(result.post_id.as_deref(), Some("1234567890_111"));

        let requests = server.received_requests().await.expect("リクエスト記録");
        let body = String::from_utf8_lossy(&requests[0].body);
        assert!(body.contains("message="), "body: {}", body);
        assert!(
            body.contains("link=https%3A%2F%2Fexample.com%2Fpost"),
            "body: {}",
            body
        );
        assert!(
            !body.contains("dummy_page_token"),
            "トークンを本文に入れない"
        );
    }

    #[tokio::test]
    async fn 画像urlがある場合はphotosへ投稿する() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/photos"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "999", "post_id": "1234567890_222"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let content = PostContent {
            text: "新着動画".to_string(),
            image_url: Some("https://example.com/thumb.jpg".to_string()),
            link_url: Some("https://example.com/video".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);
        assert_eq!(result.post_id.as_deref(), Some("1234567890_222"));

        let requests = server.received_requests().await.expect("リクエスト記録");
        let body = String::from_utf8_lossy(&requests[0].body);
        assert!(
            body.contains("url=https%3A%2F%2Fexample.com%2Fthumb.jpg"),
            "body: {}",
            body
        );
        assert!(body.contains("caption="), "body: {}", body);
    }

    #[tokio::test]
    async fn トークン期限切れは分かる形で返しトークンを出さない() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/feed"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": {"message": "Session has expired", "code": 190}
            })))
            .mount(&server)
            .await;

        let content = PostContent {
            text: "テスト".to_string(),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(!result.success);
        let msg = result.error_message.expect("エラー文");
        assert!(msg.contains("期限切れ"), "msg: {}", msg);
        assert!(!msg.contains("dummy_page_token"), "トークンを出さない");
    }

    #[test]
    fn 空のpage_idやトークンは弾く() {
        assert!(FacebookClient::new("".into(), "tok".into(), "a".into()).is_err());
        assert!(FacebookClient::new("123".into(), "".into(), "a".into()).is_err());
    }

    #[test]
    fn 名前と文字数上限() {
        let client =
            FacebookClient::new("123".into(), "tok".into(), "facebook-main".into()).unwrap();
        assert_eq!(client.name(), "facebook");
        assert_eq!(client.account_name(), "facebook-main");
        assert_eq!(client.max_characters(), 63_206);
    }
}
