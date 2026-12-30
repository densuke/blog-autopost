pub mod bluesky;
pub mod facebook;
pub mod mastodon;
pub mod misskey;
pub mod models;
pub mod threads;
pub mod traits;
pub mod x;

use reqwest::Client;

/// バイト列が対応する画像形式かどうかをマジックバイトで判定する。
///
/// HTMLやリダイレクト結果(例: og:imageに動画URLが入っていた場合)など、
/// 画像でないものを弾くために使う。
pub fn is_supported_image(bytes: &[u8]) -> bool {
    image::guess_format(bytes).is_ok()
}

/// 画像バイト列のマジックバイトからアップロード用の MIME タイプとファイル名を返す。
///
/// `ImageResizer` が PNG/JPEG 以外や上限超過画像を JPEG へ再エンコードするため、
/// 送信直前の実バイト列から判定することで Content-Type の食い違いを防ぐ。
pub fn detect_upload_image_meta(bytes: &[u8]) -> (&'static str, &'static str) {
    match image::guess_format(bytes) {
        Ok(image::ImageFormat::Png) => ("image/png", "image.png"),
        _ => ("image/jpeg", "image.jpg"),
    }
}

/// 画像URLからバイナリとMIMEタイプをダウンロードする。
///
/// - ネットワーク/HTTPエラー時は `Err`
/// - 取得できたが中身が画像でない場合は `Ok(None)`(呼び出し側で静かにスキップ)
/// - 画像の場合は `Ok(Some((bytes, content_type)))`
pub async fn download_image(
    client: &Client,
    url: &str,
) -> anyhow::Result<Option<(Vec<u8>, String)>> {
    let response = client.get(url).send().await?;
    if !response.status().is_success() {
        return Err(anyhow::anyhow!(
            "Failed to download image: {}",
            response.status()
        ));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/octet-stream")
        .to_string();

    let bytes = response.bytes().await?.to_vec();

    if !is_supported_image(&bytes) {
        return Ok(None);
    }

    Ok(Some((bytes, content_type)))
}

/// 投稿クライアントを構築できる SNS 種別かどうかを返す。
///
/// Tumblr は `SnsConfig` に定義があるだけで、
/// `SnsClient` の実装そのものが存在しない (README の移植対象外)。
pub fn is_postable_type(sns: &crate::config::SnsConfig) -> bool {
    use crate::config::SnsConfig;
    matches!(
        sns,
        SnsConfig::Mastodon { .. }
            | SnsConfig::Misskey { .. }
            | SnsConfig::Bluesky { .. }
            | SnsConfig::Facebook { .. }
            | SnsConfig::Threads { .. }
            | SnsConfig::X { .. }
    )
}

/// 1件の設定から SNS クライアントを構築する。
///
/// 対応していない種別、または生成に失敗した場合は `None` を返す。
pub fn build_client(
    sns_conf: &crate::config::SnsConfig,
) -> Option<std::sync::Arc<dyn traits::SnsClient + Send + Sync>> {
    use crate::config::SnsConfig;
    use std::sync::Arc;

    match sns_conf {
        SnsConfig::Mastodon {
            instance_url,
            access_token,
            name,
        } => {
            mastodon::MastodonClient::new(instance_url.clone(), access_token.clone(), name.clone())
                .ok()
                .map(|c| Arc::new(c) as Arc<dyn traits::SnsClient + Send + Sync>)
        }
        SnsConfig::Misskey {
            instance_url,
            access_token,
            name,
            is_sensitive,
        } => misskey::MisskeyClient::new(instance_url.clone(), access_token.clone(), name.clone())
            .ok()
            .map(|c| {
                Arc::new(c.with_default_sensitive(is_sensitive.unwrap_or(false)))
                    as Arc<dyn traits::SnsClient + Send + Sync>
            }),
        SnsConfig::Bluesky {
            identifier,
            password,
            name,
        } => bluesky::BlueskyClient::new(identifier.clone(), password.clone(), name.clone())
            .ok()
            .map(|c| Arc::new(c) as Arc<dyn traits::SnsClient + Send + Sync>),
        SnsConfig::Facebook {
            page_id,
            page_access_token,
            name,
        } => match facebook::FacebookClient::new(
            page_id.clone(),
            page_access_token.clone(),
            name.clone(),
        ) {
            Ok(c) => Some(Arc::new(c) as Arc<dyn traits::SnsClient + Send + Sync>),
            Err(e) => {
                println!("Warning: Facebook({}) を初期化できません: {}", name, e);
                None
            }
        },
        SnsConfig::Threads {
            user_id,
            access_token,
            name,
        } => match threads::ThreadsClient::new(user_id.clone(), access_token.clone(), name.clone())
        {
            Ok(c) => Some(Arc::new(c) as Arc<dyn traits::SnsClient + Send + Sync>),
            Err(e) => {
                println!("Warning: Threads({}) を初期化できません: {}", name, e);
                None
            }
        },
        SnsConfig::X {
            consumer_key,
            consumer_secret,
            access_token,
            access_token_secret,
            name,
        } => x::XClient::new(
            consumer_key.clone(),
            consumer_secret.clone(),
            access_token.clone(),
            access_token_secret.clone(),
            name.clone(),
        )
        .ok()
        .map(|c| Arc::new(c) as Arc<dyn traits::SnsClient + Send + Sync>),
        _ => None,
    }
}

/// 設定から SNS クライアント群を構築する。
///
/// `targets` が `Some` のとき、アカウント名・表示ラベル・種別名のいずれかで
/// 絞り込む。いずれも大文字小文字を区別しない。
///
/// 戻り値の第2要素は、名前で明示的に指定されたが投稿クライアントが
/// 未実装だったアカウント名。これを呼び出し側でエラーとして示すことで、
/// 「指定したのに黙って無視された」という状況を避けられる。
///
/// `targets` が `None` (全件宛て) のときは第2要素を埋めない。
/// 未対応の種別が設定にあるだけで全件投稿が失敗しては困るため。
pub fn build_selected_clients(
    config: &crate::config::Config,
    targets: Option<&[String]>,
) -> (
    Vec<std::sync::Arc<dyn traits::SnsClient + Send + Sync>>,
    Vec<String>,
) {
    let explicit = targets.is_some_and(|t| !t.is_empty());
    let mut clients = Vec::new();
    let mut unsupported = Vec::new();

    for sns_conf in &config.sns {
        if !matches_target(sns_conf, targets) {
            continue;
        }

        if !is_postable_type(sns_conf) {
            // 名指しされたのに投稿できない種別。呼び出し側で明示するため覚えておく
            if explicit && let Some(name) = crate::web::routes::sns_account_name(sns_conf) {
                unsupported.push(name.to_string());
            }
            continue;
        }

        if let Some(client) = build_client(sns_conf) {
            clients.push(client);
        }
    }

    (clients, unsupported)
}

/// 指定が対象の設定に当てはまるかを判定する。
///
/// アカウント名・表示ラベル・種別名のいずれかに一致すればよい。
/// `targets` が `None` または空なら、すべてを対象とみなす。
fn matches_target(sns_conf: &crate::config::SnsConfig, targets: Option<&[String]>) -> bool {
    let Some(targets) = targets else {
        return true;
    };
    if targets.is_empty() {
        return true;
    }

    let account = crate::web::routes::sns_account_name(sns_conf);
    let label = crate::web::routes::sns_display_label(sns_conf);
    let type_name = crate::web::routes::sns_type_name(sns_conf);

    targets.iter().any(|t| {
        let t = t.trim();
        account.is_some_and(|a| a.eq_ignore_ascii_case(t))
            || label.as_deref().is_some_and(|l| l.eq_ignore_ascii_case(t))
            || type_name.is_some_and(|ty| ty.eq_ignore_ascii_case(t))
    })
}

/// 設定から SNS クライアントのリストを構築する。
///
/// 対応していない種別(Tumblr / 不明な設定)はスキップする。
/// クライアントの生成に失敗したアカウントもスキップされ、残りの構築は継続する。
///
/// CLI と Web UI の双方から使うため、ここに置いている。
pub fn build_clients_from_config(
    config: &crate::config::Config,
) -> Vec<std::sync::Arc<dyn traits::SnsClient + Send + Sync>> {
    build_selected_clients(config, None).0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_is_supported_image_true_for_png() {
        // PNGのマジックバイト
        let png = [0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        assert!(is_supported_image(&png));
    }

    #[test]
    fn test_is_supported_image_false_for_html() {
        let html = b"<!DOCTYPE html><html><head></head></html>";
        assert!(!is_supported_image(html));
    }

    #[test]
    fn test_is_supported_image_false_for_empty() {
        assert!(!is_supported_image(&[]));
    }

    mod download {
        use super::*;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        /// テスト用の 1x1 PNG バイト列を作る。
        fn tiny_png() -> Vec<u8> {
            use image::{ImageFormat, RgbaImage};
            let img = RgbaImage::new(1, 1);
            let mut buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(img)
                .write_to(&mut buf, ImageFormat::Png)
                .expect("PNGの生成に失敗");
            buf.into_inner()
        }

        /// 画像を取得できた場合はバイト列とContent-Typeを返す。
        #[tokio::test]
        async fn test_download_image_returns_bytes_and_mime() {
            let server = MockServer::start().await;
            let png = tiny_png();
            Mock::given(method("GET"))
                .and(path("/a.png"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_bytes(png.clone())
                        .insert_header("content-type", "image/png"),
                )
                .mount(&server)
                .await;

            let result = download_image(&Client::new(), &format!("{}/a.png", server.uri()))
                .await
                .expect("ダウンロードに失敗");

            let (bytes, mime) = result.expect("画像として認識されるはず");
            assert_eq!(bytes, png);
            assert_eq!(mime, "image/png");
        }

        /// Content-Type ヘッダが無い場合は application/octet-stream 扱いになる。
        #[tokio::test]
        async fn test_download_image_defaults_content_type() {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/noheader"))
                .respond_with(ResponseTemplate::new(200).set_body_bytes(tiny_png()))
                .mount(&server)
                .await;

            let (_, mime) = download_image(&Client::new(), &format!("{}/noheader", server.uri()))
                .await
                .unwrap()
                .expect("画像として認識されるはず");

            assert_eq!(mime, "application/octet-stream");
        }

        /// 中身が画像でない場合は Ok(None) を返し、呼び出し側で静かにスキップできる。
        #[tokio::test]
        async fn test_download_image_returns_none_for_html() {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/page"))
                .respond_with(
                    ResponseTemplate::new(200)
                        .set_body_string("<!DOCTYPE html><html></html>")
                        .insert_header("content-type", "text/html"),
                )
                .mount(&server)
                .await;

            let result = download_image(&Client::new(), &format!("{}/page", server.uri()))
                .await
                .expect("HTTPとしては成功しているのでErrにはならない");

            assert!(result.is_none());
        }

        /// HTTPエラー応答は Err になる。
        #[tokio::test]
        async fn test_download_image_errors_on_404() {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/missing"))
                .respond_with(ResponseTemplate::new(404))
                .mount(&server)
                .await;

            let result = download_image(&Client::new(), &format!("{}/missing", server.uri())).await;

            assert!(result.is_err());
            let msg = result.unwrap_err().to_string();
            assert!(
                msg.contains("404"),
                "エラーメッセージにステータスを含むこと: {}",
                msg
            );
        }

        #[tokio::test]
        async fn test_download_image_errors_on_500() {
            let server = MockServer::start().await;
            Mock::given(method("GET"))
                .and(path("/boom"))
                .respond_with(ResponseTemplate::new(500))
                .mount(&server)
                .await;

            assert!(
                download_image(&Client::new(), &format!("{}/boom", server.uri()))
                    .await
                    .is_err()
            );
        }

        /// 接続できないURLはネットワークエラーとして Err になる。
        #[tokio::test]
        async fn test_download_image_errors_on_connection_failure() {
            // 起動直後に停止したサーバのURIを使い、接続不能な状態を作る
            let uri = {
                let server = MockServer::start().await;
                server.uri()
            };

            assert!(
                download_image(&Client::new(), &format!("{}/x.png", uri))
                    .await
                    .is_err()
            );
        }
    }

    mod build_clients {
        use super::*;
        use crate::config::{Config, SnsConfig};
        use std::collections::HashMap;

        fn config_with(sns: Vec<SnsConfig>) -> Config {
            Config {
                announcement_text: None,
                ai_generated_note: None,
                blog: None,
                sns,
                templates: HashMap::new(),
                default_allowed_timings: None,
                allowed_timings_tolerance_minutes: None,
                allowed_timings: None,
                scheduled_posts: None,
                web_auth: None,
                mcp: None,
                extra: HashMap::new(),
            }
        }

        #[test]
        fn test_empty_config_builds_nothing() {
            assert!(build_clients_from_config(&config_with(vec![])).is_empty());
        }

        /// 対応する4種がすべて構築され、順序も設定どおりになる。
        #[test]
        fn test_builds_all_supported_kinds() {
            let clients = build_clients_from_config(&config_with(vec![
                SnsConfig::Mastodon {
                    name: "mstdn-main".to_string(),
                    instance_url: "https://mstdn.example.com".to_string(),
                    access_token: "t".to_string(),
                },
                SnsConfig::Misskey {
                    name: "misskey-main".to_string(),
                    instance_url: "https://misskey.example.com".to_string(),
                    access_token: "t".to_string(),
                    is_sensitive: None,
                },
                SnsConfig::Bluesky {
                    name: "bsky-main".to_string(),
                    identifier: "id".to_string(),
                    password: "pw".to_string(),
                },
                SnsConfig::Threads {
                    name: "threads-main".to_string(),
                    user_id: "12345".to_string(),
                    access_token: "token".to_string(),
                },
                SnsConfig::X {
                    name: "x-main".to_string(),
                    consumer_key: "ck".to_string(),
                    consumer_secret: "cs".to_string(),
                    access_token: "at".to_string(),
                    access_token_secret: "ats".to_string(),
                },
            ]));

            let kinds: Vec<&str> = clients.iter().map(|c| c.name()).collect();
            assert_eq!(
                kinds,
                vec!["mastodon", "misskey", "bluesky", "threads", "x"]
            );

            let accounts: Vec<&str> = clients.iter().map(|c| c.account_name()).collect();
            assert_eq!(
                accounts,
                vec![
                    "mstdn-main",
                    "misskey-main",
                    "bsky-main",
                    "threads-main",
                    "x-main"
                ]
            );
        }

        /// 移植対象外や不明な設定はスキップされ、残りの構築は継続する。
        #[test]
        fn test_skips_unsupported_kinds() {
            let clients = build_clients_from_config(&config_with(vec![
                SnsConfig::Tumblr {
                    name: "tumblr-main".to_string(),
                    consumer_key: "ck".to_string(),
                    consumer_secret: "cs".to_string(),
                    oauth_token: "ot".to_string(),
                    oauth_secret: "os".to_string(),
                    blog_identifier: "b".to_string(),
                },
                SnsConfig::Unknown,
                SnsConfig::Mastodon {
                    name: "mstdn-main".to_string(),
                    instance_url: "https://mstdn.example.com".to_string(),
                    access_token: "t".to_string(),
                },
            ]));

            assert_eq!(clients.len(), 1);
            assert_eq!(clients[0].account_name(), "mstdn-main");
        }

        /// 同じ種別の複数アカウントもそれぞれ構築される。
        #[test]
        fn test_builds_multiple_accounts_of_same_kind() {
            let clients = build_clients_from_config(&config_with(vec![
                SnsConfig::Mastodon {
                    name: "mstdn-main".to_string(),
                    instance_url: "https://a.example.com".to_string(),
                    access_token: "t".to_string(),
                },
                SnsConfig::Mastodon {
                    name: "mstdn-sub".to_string(),
                    instance_url: "https://b.example.com".to_string(),
                    access_token: "t".to_string(),
                },
            ]));

            assert_eq!(clients.len(), 2);
            assert_eq!(clients[1].account_name(), "mstdn-sub");
        }
    }

    mod selected_clients {
        use super::*;
        use crate::config::{Config, SnsConfig};
        use std::collections::HashMap;

        /// SNS 設定だけを差し替えた設定を作る。
        fn config_with(sns: Vec<SnsConfig>) -> Config {
            Config {
                announcement_text: None,
                ai_generated_note: None,
                blog: None,
                sns,
                templates: HashMap::new(),
                default_allowed_timings: None,
                allowed_timings_tolerance_minutes: None,
                allowed_timings: None,
                scheduled_posts: None,
                web_auth: None,
                mcp: None,
                extra: HashMap::new(),
            }
        }

        /// 検証用に対応種別2件と未対応種別1件を並べた設定を作る。
        fn sample_config() -> Config {
            config_with(vec![
                SnsConfig::Mastodon {
                    name: "mstdn-main".to_string(),
                    instance_url: "https://mstdn.example.com".to_string(),
                    access_token: "t".to_string(),
                },
                SnsConfig::Bluesky {
                    name: "bsky-main".to_string(),
                    identifier: "user.example.com".to_string(),
                    password: "pw".to_string(),
                },
                SnsConfig::Tumblr {
                    name: "tumblr-main".to_string(),
                    consumer_key: "ck".to_string(),
                    consumer_secret: "cs".to_string(),
                    oauth_token: "ot".to_string(),
                    oauth_secret: "os".to_string(),
                    blog_identifier: "b".to_string(),
                },
            ])
        }

        #[test]
        fn 投稿できる種別を判定できる() {
            assert!(is_postable_type(&SnsConfig::Mastodon {
                name: "n".to_string(),
                instance_url: "https://mstdn.example.com".to_string(),
                access_token: "t".to_string(),
            }));

            assert!(is_postable_type(&SnsConfig::Threads {
                name: "n".to_string(),
                user_id: "u".to_string(),
                access_token: "t".to_string(),
            }));
            // SnsConfig に定義があるだけで SnsClient の実装が無い
            assert!(!is_postable_type(&SnsConfig::Tumblr {
                name: "n".to_string(),
                consumer_key: "ck".to_string(),
                consumer_secret: "cs".to_string(),
                oauth_token: "ot".to_string(),
                oauth_secret: "os".to_string(),
                blog_identifier: "b".to_string(),
            }));
            assert!(!is_postable_type(&SnsConfig::Unknown));
        }

        #[test]
        fn 指定なしなら投稿できる全件を返す() {
            let (clients, unsupported) = build_selected_clients(&sample_config(), None);

            assert_eq!(clients.len(), 2);
            // 全件宛てでは未対応種別をエラーにしない
            assert!(unsupported.is_empty());
        }

        #[test]
        fn 空の指定は指定なしと同じ扱いになる() {
            let (clients, unsupported) = build_selected_clients(&sample_config(), Some(&[]));

            assert_eq!(clients.len(), 2);
            assert!(unsupported.is_empty());
        }

        #[test]
        fn アカウント名で絞り込める() {
            let targets = vec!["bsky-main".to_string()];
            let (clients, _) = build_selected_clients(&sample_config(), Some(&targets));

            assert_eq!(clients.len(), 1);
            assert_eq!(clients[0].account_name(), "bsky-main");
        }

        #[test]
        fn 種別名で絞り込める() {
            let targets = vec!["mastodon".to_string()];
            let (clients, _) = build_selected_clients(&sample_config(), Some(&targets));

            assert_eq!(clients.len(), 1);
            assert_eq!(clients[0].account_name(), "mstdn-main");
        }

        #[test]
        fn 表示ラベルで絞り込める() {
            let targets = vec!["Bluesky (bsky-main)".to_string()];
            let (clients, _) = build_selected_clients(&sample_config(), Some(&targets));

            assert_eq!(clients.len(), 1);
            assert_eq!(clients[0].account_name(), "bsky-main");
        }

        #[test]
        fn 大文字小文字と空白を無視して絞り込める() {
            let targets = vec![" MSTDN-Main ".to_string()];
            let (clients, _) = build_selected_clients(&sample_config(), Some(&targets));

            assert_eq!(clients.len(), 1);
            assert_eq!(clients[0].account_name(), "mstdn-main");
        }

        #[test]
        fn 名指しされた未対応種別は第2要素で返る() {
            let targets = vec!["tumblr-main".to_string()];
            let (clients, unsupported) = build_selected_clients(&sample_config(), Some(&targets));

            assert!(clients.is_empty());
            // 黙って無視せず、呼び出し側が明示できるようにする
            assert_eq!(unsupported, vec!["tumblr-main".to_string()]);
        }

        #[test]
        fn 一致しない指定は何も返さない() {
            let targets = vec!["no-such-account".to_string()];
            let (clients, unsupported) = build_selected_clients(&sample_config(), Some(&targets));

            assert!(clients.is_empty());
            assert!(unsupported.is_empty());
        }

        #[test]
        fn 複数の指定をまとめて解決できる() {
            let targets = vec!["mstdn-main".to_string(), "bsky-main".to_string()];
            let (clients, _) = build_selected_clients(&sample_config(), Some(&targets));

            assert_eq!(clients.len(), 2);
        }

        #[test]
        fn build_clientは未対応種別でnoneを返す() {
            assert!(build_client(&SnsConfig::Unknown).is_none());
            assert!(
                build_client(&SnsConfig::Mastodon {
                    name: "n".to_string(),
                    instance_url: "https://mstdn.example.com".to_string(),
                    access_token: "t".to_string(),
                })
                .is_some()
            );
        }

        #[test]
        fn detect_upload_image_metaは実フォーマットからmimeとファイル名を判定する() {
            use image::{ImageFormat, RgbaImage};

            let mut png_buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgba8(RgbaImage::new(1, 1))
                .write_to(&mut png_buf, ImageFormat::Png)
                .unwrap();
            assert_eq!(
                detect_upload_image_meta(&png_buf.into_inner()),
                ("image/png", "image.png")
            );

            let mut jpg_buf = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::new(1, 1))
                .write_to(&mut jpg_buf, ImageFormat::Jpeg)
                .unwrap();
            assert_eq!(
                detect_upload_image_meta(&jpg_buf.into_inner()),
                ("image/jpeg", "image.jpg")
            );
            assert_eq!(
                detect_upload_image_meta(b"unknown"),
                ("image/jpeg", "image.jpg")
            );
        }
    }
}
