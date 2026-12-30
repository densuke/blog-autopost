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
    /// ページID（数値ID）とページアクセストークン（ユーザートークンではない）で作る。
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
            Some(10) | Some(200..=299) => {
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

    /// 本文中の最初の http(s) URL を取り出す。
    fn first_url_in_text(text: &str) -> Option<String> {
        text.split_whitespace()
            .find(|w| w.starts_with("http://") || w.starts_with("https://"))
            .map(|w| w.trim_end_matches(['。', '、', ')', '）']).to_string())
    }

    /// ローカル画像を未公開写真としてアップロードし、media_fbidを返す。
    async fn upload_local_photo(&self, path: &str) -> anyhow::Result<String> {
        let bytes = std::fs::read(path)?;
        let resizer = crate::image_resizer::ImageResizer::new(false);
        let resized_bytes = resizer.resize_image_data(&bytes, "facebook")?;
        let (mime, file_name) = super::detect_upload_image_meta(&resized_bytes);
        let part = reqwest::multipart::Part::bytes(resized_bytes)
            .file_name(file_name)
            .mime_str(mime)?;
        let form = reqwest::multipart::Form::new()
            .part("source", part)
            .text("published", "false");
        let url = format!("{}/{}/photos", self.base_url, self.page_id);
        let response = self
            .client
            .post(&url)
            .header(
                header::AUTHORIZATION,
                format!("Bearer {}", self.page_access_token),
            )
            .multipart(form)
            .send()
            .await?;
        let status = response.status();
        let body = response.text().await?;
        if !status.is_success() {
            anyhow::bail!("{}", Self::describe_error(status, &body));
        }
        let id = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v.get("id").and_then(|i| i.as_str().map(|s| s.to_string())))
            .ok_or_else(|| anyhow::anyhow!("Facebook写真アップロードでidが返りませんでした"))?;
        Ok(id)
    }

    async fn send_form(
        &self,
        path: &str,
        form: Vec<(String, String)>,
    ) -> anyhow::Result<PostResult> {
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
        // リンクは明示指定を優先し、無ければ本文中の最初のURLを使う
        // (runnerは記事URLを本文に埋め込み、link_urlを渡さないため)。
        let link_url = content
            .link_url
            .clone()
            .or_else(|| Self::first_url_in_text(&content.text));
        // Facebook Page の feed / photos には汎用的な投稿単位AI生成フラグがない
        // (is_ai_generated は Reels 等の一部エンドポイント向け)。そのため文末注記で明示する。
        let post_text = content.format_text_with_ai_note(&content.text);

        // ローカル添付画像: 未公開写真として上げ、feedのattached_mediaにまとめる。
        if let Some(paths) = &content.media_paths
            && !paths.is_empty()
        {
            let mut media_fbids = Vec::new();
            for path in paths {
                match self.upload_local_photo(path).await {
                    Ok(id) => media_fbids.push(id),
                    Err(e) => println!("Warning: Failed to upload local media to Facebook: {}", e),
                }
            }
            if !media_fbids.is_empty() {
                let mut form = vec![("message".to_string(), post_text.clone())];
                if let Some(link) = &link_url {
                    form.push(("link".to_string(), link.clone()));
                }
                for (i, id) in media_fbids.iter().enumerate() {
                    form.push((
                        format!("attached_media[{}]", i),
                        format!("{{\"media_fbid\":\"{}\"}}", id),
                    ));
                }
                return self.send_form("feed", form).await;
            }
            println!(
                "Warning: Facebookへのローカル画像アップロードに失敗したため、本文のみ投稿します"
            );
        }

        // 画像URLがある場合は写真投稿にする。失敗したらfeedへ劣化運転する
        // (og:imageが取得できないだけで記事投稿全体を失敗させない)。
        if let Some(image_url) = &content.image_url {
            let mut caption = content.text.clone();
            if let Some(link) = &link_url
                && !caption.contains(link.as_str())
            {
                caption = format!("{}\n{}", caption, link);
            }
            let caption = content.format_text_with_ai_note(&caption);
            let photo_result = self
                .send_form(
                    "photos",
                    vec![
                        ("url".to_string(), image_url.clone()),
                        ("caption".to_string(), caption),
                    ],
                )
                .await?;
            if photo_result.success {
                return Ok(photo_result);
            }
            println!(
                "Warning: Facebook写真投稿に失敗したため、リンク投稿へ切り替えます: {}",
                photo_result.error_message.as_deref().unwrap_or("")
            );
        }

        let mut form = vec![("message".to_string(), post_text)];
        if let Some(link) = &link_url {
            form.push(("link".to_string(), link.clone()));
        }
        self.send_form("feed", form).await
    }

    fn max_characters(&self) -> usize {
        // Facebookの投稿本文の上限（概ね63,206文字）
        63_206
    }

    fn embeds_link_separately(&self) -> bool {
        true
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

    #[tokio::test]
    async fn 写真投稿が失敗したらfeedへ劣化運転する() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/photos"))
            .respond_with(ResponseTemplate::new(400).set_body_json(serde_json::json!({
                "error": {"message": "Could not fetch image", "code": 100}
            })))
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/1234567890/feed"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "1234567890_333"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let content = PostContent {
            text: "記事 https://example.com/post".to_string(),
            image_url: Some("https://example.com/thumb.webp".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);
        assert_eq!(result.post_id.as_deref(), Some("1234567890_333"));
    }

    #[tokio::test]
    async fn ローカル画像はattached_mediaで投稿する() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/photos"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "555"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/1234567890/feed"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "1234567890_444"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::tempdir().expect("一時ディレクトリ");
        let file = dir.path().join("img.png");
        let mut png_buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(1, 1))
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .expect("PNG生成");
        std::fs::write(&file, png_buf.into_inner()).expect("一時ファイル");

        let content = PostContent {
            text: "写真付き".to_string(),
            media_paths: Some(vec![file.to_string_lossy().to_string()]),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let upload_body = String::from_utf8_lossy(&requests[0].body);
        assert!(upload_body.contains("image/png"), "body: {}", upload_body);
        let feed_body = String::from_utf8_lossy(&requests[1].body);
        assert!(feed_body.contains("attached_media"), "body: {}", feed_body);
        assert!(feed_body.contains("555"), "body: {}", feed_body);
    }

    #[tokio::test]
    async fn 画像投稿のcaptionに本文既出urlを二重追記しない() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/photos"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "999", "post_id": "1234567890_555"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let content = PostContent {
            text: "新着記事 https://example.com/post".to_string(),
            image_url: Some("https://example.com/thumb.jpg".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let body = String::from_utf8_lossy(&requests[0].body);
        let encoded_url = "https%3A%2F%2Fexample.com%2Fpost";
        assert_eq!(
            body.matches(encoded_url).count(),
            1,
            "URLが二重追記されている: {}",
            body
        );
    }

    #[test]
    fn 本文中のurlをリンクとして取り出す() {
        assert_eq!(
            FacebookClient::first_url_in_text("記事はこちら https://example.com/a 。"),
            Some("https://example.com/a".to_string())
        );
        assert_eq!(FacebookClient::first_url_in_text("URLなし"), None);
    }

    #[test]
    fn 名前と文字数上限() {
        let client =
            FacebookClient::new("123".into(), "tok".into(), "facebook-main".into()).unwrap();
        assert_eq!(client.name(), "facebook");
        assert_eq!(client.account_name(), "facebook-main");
        assert_eq!(client.max_characters(), 63_206);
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
    async fn ai生成のfeed投稿はmessage末尾に注記が付く() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/feed"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "1234567890_ai1"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let content = PostContent {
            text: "ブログを更新しました".to_string(),
            ai_generated: true,
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let form = parse_form(&requests[0].body);
        assert_eq!(
            form.get("message").map(String::as_str),
            Some(
                format!(
                    "ブログを更新しました\n\n{}",
                    crate::sns::models::DEFAULT_AI_GENERATED_NOTE
                )
                .as_str()
            )
        );
    }

    #[tokio::test]
    async fn ai生成のphotos投稿はcaption末尾に注記が付く() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/photos"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "999", "post_id": "1234567890_ai2"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let content = PostContent {
            text: "新着記事".to_string(),
            image_url: Some("https://example.com/thumb.jpg".to_string()),
            link_url: Some("https://example.com/post".to_string()),
            ai_generated: true,
            ai_generated_note: Some("※ AI生成記事".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let form = parse_form(&requests[0].body);
        assert_eq!(
            form.get("caption").map(String::as_str),
            Some("新着記事\nhttps://example.com/post\n\n※ AI生成記事")
        );
    }

    #[tokio::test]
    async fn ai生成のローカル画像投稿はmessage末尾に注記が付く() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/1234567890/photos"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"id": "555"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("POST"))
            .and(path("/1234567890/feed"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"id": "1234567890_ai3"})),
            )
            .expect(1)
            .mount(&server)
            .await;

        let dir = tempfile::TempDir::new().expect("一時ディレクトリ");
        let file = dir.path().join("img.png");
        let mut png_buf = std::io::Cursor::new(Vec::new());
        image::DynamicImage::ImageRgba8(image::RgbaImage::new(1, 1))
            .write_to(&mut png_buf, image::ImageFormat::Png)
            .expect("PNG生成");
        std::fs::write(&file, png_buf.into_inner()).expect("一時ファイル");

        let content = PostContent {
            text: "写真付き".to_string(),
            media_paths: Some(vec![file.to_string_lossy().to_string()]),
            ai_generated: true,
            ai_generated_note: Some("※ AI写真付き".to_string()),
            ..Default::default()
        };
        let result = client_for(&server).post(&content).await.expect("投稿失敗");
        assert!(result.success);

        let requests = server.received_requests().await.expect("リクエスト記録");
        let feed_form = parse_form(&requests[1].body);
        assert_eq!(
            feed_form.get("message").map(String::as_str),
            Some("写真付き\n\n※ AI写真付き")
        );
    }
}
