//! `post` サブコマンド。
//!
//! 任意のテキストを指定したSNSへ手動投稿する。

use blog_autopost_rs::config::{self, Config};
use blog_autopost_rs::sns::{
    bluesky::BlueskyClient, facebook::FacebookClient, mastodon::MastodonClient,
    misskey::MisskeyClient, models::PostContent, threads::ThreadsClient, traits::SnsClient,
};
use std::sync::Arc;

use crate::cli::Cli;
use crate::commands::length_check::check_length_with_options;
use crate::commands::sns_selector::SnsSelector;

/// 投稿先の指定をまとめたもの。
///
/// CLIの引数が多いため、サブコマンドの値をそのまま受け渡す。
pub struct PostArgs {
    pub text: String,
    pub sns: Option<String>,
    pub instance_url: Option<String>,
    pub token: Option<String>,
    pub media: Option<Vec<String>>,
    pub link: Option<String>,
}

/// 設定と CLI 引数から `post` サブコマンド用の SNS クライアント群を構築する。
///
/// `--instance-url` / `--token` が未指定の場合は共通ファクトリ [`blog_autopost_rs::sns::build_client`]
/// を利用する。上書き引数が指定された場合でも、Facebook / Threads / X には
/// 他 SNS 向けの値が混入しないよう `config.yml` の値のみを使う。
fn build_post_clients(
    config_data: &Config,
    sns: Option<&str>,
    instance_url: Option<&str>,
    token: Option<&str>,
) -> anyhow::Result<Vec<Arc<dyn SnsClient + Send + Sync>>> {
    let mut sns_clients: Vec<Arc<dyn SnsClient + Send + Sync>> = Vec::new();
    let selector = SnsSelector::parse(sns);
    let has_override = instance_url.is_some() || token.is_some();

    // 1. config.yml の設定をフィルタしてクライアントを構築する
    for sns_conf in &config_data.sns {
        if !has_override {
            let matched = match sns_conf {
                config::SnsConfig::Mastodon { name, .. } => selector.matches("mastodon", name),
                config::SnsConfig::Misskey { name, .. } => selector.matches("misskey", name),
                config::SnsConfig::Bluesky { name, .. } => selector.matches("bluesky", name),
                config::SnsConfig::Facebook { name, .. } => selector.matches("facebook", name),
                config::SnsConfig::Threads { name, .. } => selector.matches("threads", name),
                config::SnsConfig::X { name, .. } => selector.matches("x", name),
                _ => false,
            };
            if matched && let Some(client) = blog_autopost_rs::sns::build_client(sns_conf) {
                sns_clients.push(client);
            }
            continue;
        }

        match sns_conf {
            config::SnsConfig::Mastodon {
                instance_url: conf_url,
                access_token: conf_token,
                name,
            } => {
                if selector.matches("mastodon", name) {
                    let url = instance_url.unwrap_or(conf_url).to_string();
                    let tok = token.unwrap_or(conf_token).to_string();
                    if let Ok(client) = MastodonClient::new(url, tok, name.clone()) {
                        sns_clients.push(Arc::new(client));
                    }
                }
            }
            config::SnsConfig::Misskey {
                instance_url: conf_url,
                access_token: conf_token,
                name,
                is_sensitive,
            } => {
                if selector.matches("misskey", name) {
                    let url = instance_url.unwrap_or(conf_url).to_string();
                    let tok = token.unwrap_or(conf_token).to_string();
                    if let Ok(client) = MisskeyClient::new(url, tok, name.clone()) {
                        sns_clients.push(Arc::new(
                            client.with_default_sensitive(is_sensitive.unwrap_or(false)),
                        ));
                    }
                }
            }
            config::SnsConfig::Bluesky {
                identifier: conf_id,
                password: conf_pw,
                name,
            } => {
                if selector.matches("bluesky", name) {
                    let id = instance_url.unwrap_or(conf_id).to_string();
                    let pw = token.unwrap_or(conf_pw).to_string();
                    if let Ok(client) = BlueskyClient::new(id, pw, name.clone()) {
                        sns_clients.push(Arc::new(client));
                    }
                }
            }
            config::SnsConfig::Facebook { name, .. } if selector.matches("facebook", name) => {
                if let Some(client) = blog_autopost_rs::sns::build_client(sns_conf) {
                    sns_clients.push(client);
                }
            }
            config::SnsConfig::Threads { name, .. } if selector.matches("threads", name) => {
                if let Some(client) = blog_autopost_rs::sns::build_client(sns_conf) {
                    sns_clients.push(client);
                }
            }
            config::SnsConfig::X { name, .. } if selector.matches("x", name) => {
                if let Some(client) = blog_autopost_rs::sns::build_client(sns_conf) {
                    sns_clients.push(client);
                }
            }
            _ => {}
        }
    }

    // 2. config.yml に一致する設定がない場合、CLI 引数からの直接指定へフォールバックする
    if sns_clients.is_empty()
        && let Some(sns_val) = sns
    {
        let first_sns = sns_val
            .split(',')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        match first_sns.as_str() {
            "mastodon" => {
                let url = instance_url
                    .ok_or_else(|| {
                        anyhow::anyhow!("instance_url must be provided via CLI or config.yml")
                    })?
                    .to_string();
                let tok = token
                    .ok_or_else(|| anyhow::anyhow!("token must be provided via CLI or config.yml"))?
                    .to_string();
                let client = MastodonClient::new(url, tok, "CLI_User".to_string())?;
                sns_clients.push(Arc::new(client));
            }
            "misskey" => {
                let url = instance_url
                    .ok_or_else(|| {
                        anyhow::anyhow!("instance_url must be provided via CLI or config.yml")
                    })?
                    .to_string();
                let tok = token
                    .ok_or_else(|| anyhow::anyhow!("token must be provided via CLI or config.yml"))?
                    .to_string();
                let client = MisskeyClient::new(url, tok, "CLI_User".to_string())?;
                sns_clients.push(Arc::new(client));
            }
            "bluesky" => {
                let id = instance_url
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "identifier must be provided via CLI (instance_url) or config.yml"
                        )
                    })?
                    .to_string();
                let pw = token
                    .ok_or_else(|| {
                        anyhow::anyhow!("password must be provided via CLI (token) or config.yml")
                    })?
                    .to_string();
                let client = BlueskyClient::new(id, pw, "CLI_User".to_string())?;
                sns_clients.push(Arc::new(client));
            }
            "facebook" => {
                let page_id = instance_url
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "page_id must be provided via CLI (instance_url) or config.yml"
                        )
                    })?
                    .to_string();
                let tok = token
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "page access token must be provided via CLI (token) or config.yml"
                        )
                    })?
                    .to_string();
                let client = FacebookClient::new(page_id, tok, "CLI_User".to_string())?;
                sns_clients.push(Arc::new(client));
            }
            "threads" => {
                let user_id = instance_url
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "user_id must be provided via CLI (instance_url) or config.yml"
                        )
                    })?
                    .to_string();
                let tok = token
                    .ok_or_else(|| {
                        anyhow::anyhow!(
                            "threads access token must be provided via CLI (token) or config.yml"
                        )
                    })?
                    .to_string();
                let client = ThreadsClient::new(user_id, tok, "CLI_User".to_string())?;
                sns_clients.push(Arc::new(client));
            }
            "x" => {
                println!(
                    "X (Twitter) requires consumer credentials in config.yml. Cannot post without configuration."
                );
            }
            _ => {}
        }
    }

    Ok(sns_clients)
}

/// 指定されたSNSへテキストを投稿する。
///
/// 送信前に各SNSの文字数上限を確認し、1つでも超過している場合は
/// どのSNSへも投稿せずに中止する。
pub async fn run(args: PostArgs, config_data: &Config, cli: &Cli) -> anyhow::Result<()> {
    let PostArgs {
        text,
        sns,
        instance_url,
        token,
        media,
        link,
    } = args;

    let sns_clients = build_post_clients(
        config_data,
        sns.as_deref(),
        instance_url.as_deref(),
        token.as_deref(),
    )?;

    if sns_clients.is_empty() {
        println!("Error: No valid SNS target configured or specified.");
        return Ok(());
    }

    // 3. 送信前の文字数チェック
    let mut client_post_contents = Vec::new();
    let mut length_errors = Vec::new();

    for client in &sns_clients {
        match check_length_with_options(
            client.as_ref(),
            &text,
            link.as_deref(),
            cli.ai_generated,
            config_data.ai_generated_note.as_deref(),
        ) {
            Some(err) => length_errors.push(err),
            None => client_post_contents.push((
                client.clone(),
                PostContent {
                    text: text.clone(),
                    image_url: None,
                    media_paths: media.clone(),
                    link_url: link.clone(),
                    sensitive: cli.sensitive,
                    ai_generated: cli.ai_generated,
                    ai_generated_note: config_data.ai_generated_note.clone(),
                },
            )),
        }
    }

    if !length_errors.is_empty() {
        println!("Error: 送信テキストがSNSの文字数上限を超えています。送信を中止しました。");
        for err in length_errors {
            println!("  - {}", err);
        }
        return Ok(());
    }

    // 4. 選択されたすべてのSNSへ投稿する
    for (client, content) in client_post_contents {
        println!(
            "Posting to {} ({})...",
            client.name(),
            client.account_name()
        );
        match client.post(&content).await {
            Ok(result) => {
                if result.success {
                    println!(
                        "Successfully posted to {}! ID: {:?}",
                        client.name(),
                        result.post_id
                    );
                } else {
                    println!(
                        "Failed to post to {}: {:?}",
                        client.name(),
                        result.error_message
                    );
                }
            }
            Err(e) => {
                println!("Error posting to {}: {:?}", client.name(), e);
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use blog_autopost_rs::config::SnsConfig;
    use std::collections::HashMap;

    fn full_config() -> Config {
        Config {
            announcement_text: None,
            ai_generated_note: None,
            blog: None,
            sns: vec![
                SnsConfig::Mastodon {
                    name: "mstdn-main".to_string(),
                    instance_url: "https://mstdn.example.com".to_string(),
                    access_token: "m-tok".to_string(),
                },
                SnsConfig::Misskey {
                    name: "misskey-main".to_string(),
                    instance_url: "https://misskey.example.com".to_string(),
                    access_token: "mk-tok".to_string(),
                    is_sensitive: None,
                },
                SnsConfig::Bluesky {
                    name: "bsky-main".to_string(),
                    identifier: "user.example.com".to_string(),
                    password: "pw".to_string(),
                },
                SnsConfig::Facebook {
                    name: "fb-main".to_string(),
                    page_id: "123".to_string(),
                    page_access_token: "fb-tok".to_string(),
                },
                SnsConfig::Threads {
                    name: "threads-main".to_string(),
                    user_id: "456".to_string(),
                    access_token: "th-tok".to_string(),
                },
                SnsConfig::X {
                    name: "x-main".to_string(),
                    consumer_key: "ck".to_string(),
                    consumer_secret: "cs".to_string(),
                    access_token: "at".to_string(),
                    access_token_secret: "ats".to_string(),
                },
            ],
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

    fn empty_config() -> Config {
        Config {
            announcement_text: None,
            ai_generated_note: None,
            blog: None,
            sns: vec![],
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
    fn 全種別からthreadsを含む6件が構築される() {
        let clients = build_post_clients(&full_config(), None, None, None).unwrap();
        let kinds: Vec<&str> = clients.iter().map(|c| c.name()).collect();
        assert_eq!(
            kinds,
            vec!["mastodon", "misskey", "bluesky", "facebook", "threads", "x"]
        );
    }

    #[test]
    fn threadsのみ選択および除外できる() {
        let only = build_post_clients(&full_config(), Some("threads"), None, None).unwrap();
        assert_eq!(only.len(), 1);
        assert_eq!(only[0].account_name(), "threads-main");

        let excluded = build_post_clients(&full_config(), Some("-threads"), None, None).unwrap();
        assert_eq!(excluded.len(), 5);
        assert!(excluded.iter().all(|c| c.name() != "threads"));
    }

    #[test]
    fn 上書き引数ありでも全種別を安全に構築できる() {
        let clients = build_post_clients(
            &full_config(),
            None,
            Some("https://override.example.com"),
            Some("override-tok"),
        )
        .unwrap();
        assert_eq!(clients.len(), 6);
    }

    #[test]
    fn cliフォールバックは引数不足時にpanicせずエラーを返す() {
        let empty = empty_config();
        for kind in ["mastodon", "misskey", "bluesky", "facebook", "threads"] {
            assert!(
                build_post_clients(&empty, Some(kind), None, None).is_err(),
                "{kind} は引数不足時に Err を返すべき"
            );
            assert!(
                build_post_clients(&empty, Some(kind), Some("id"), None).is_err(),
                "{kind} は token 不足時に Err を返すべき"
            );
        }
    }

    #[test]
    fn cliフォールバックでthreadsを構築できる() {
        let clients =
            build_post_clients(&empty_config(), Some("threads"), Some("12345"), Some("tok"))
                .unwrap();
        assert_eq!(clients.len(), 1);
        assert_eq!(clients[0].name(), "threads");
        assert_eq!(clients[0].account_name(), "CLI_User");
    }

    #[test]
    fn cliフォールバックでxは空リストになる() {
        let clients = build_post_clients(&empty_config(), Some("x"), None, None).unwrap();
        assert!(clients.is_empty());
    }
}
