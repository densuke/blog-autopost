//! `run` サブコマンド。
//!
//! スケジューラを起動し、RSS監視と予約投稿の実行を定期的に行い続ける。

use blog_autopost_rs::config::Config;
use blog_autopost_rs::{article, runner, scheduled, text};

use crate::cli::Cli;
use crate::commands::{build_sns_clients, feed_targets};

/// 終了シグナル（SIGINT / Unix では SIGTERM も含む）を待機する。
async fn wait_for_shutdown_signal() {
    #[cfg(unix)]
    {
        let mut sigterm = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM ハンドラの登録に失敗しました");
        tokio::select! {
            _ = tokio::signal::ctrl_c() => {
                println!("Received Ctrl+C. Shutting down scheduler...");
            }
            _ = sigterm.recv() => {
                println!("Received SIGTERM. Shutting down scheduler...");
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tokio::signal::ctrl_c().await;
        println!("Received Ctrl+C. Shutting down scheduler...");
    }
}

/// デーモンとしてスケジューラを起動する。
pub async fn run(config_data: Config, cli: &Cli, dry_run: bool) -> anyhow::Result<()> {
    println!("Starting blog-autopost-rs scheduler...");
    if dry_run {
        println!("*** DRY RUN MODE ENABLED ***");
    }

    // SnsClient のリストを生成
    let sns_clients = build_sns_clients(&config_data);

    if sns_clients.is_empty() {
        println!("Warning: No valid SNS clients configured.");
    }

    // 設定済みの全フィードを対象にする（check / touch と仕様を統一）
    let feeds = feed_targets(&config_data);
    if feeds.is_empty() {
        println!("Warning: No feed_url configured. Runner will not fetch anything.");
    }

    let fetcher = article::feed_fetcher::DefaultFeedFetcher::new();
    let store = article::store::JsonArticleStore::new("data/articles.json");
    let text_optimizer = text::optimizer::DefaultTextOptimizer::new();
    let image_extractor = article::image_extractor::OgpImageExtractor::new();

    // dataディレクトリが無ければ作成する
    std::fs::create_dir_all("data").ok();

    let retention_hours = config_data.effective_completed_retention_hours();
    let ai_generated_note = config_data.ai_generated_note.clone();

    let runner = std::sync::Arc::new(
        runner::Runner::new(
            fetcher,
            store,
            text_optimizer,
            image_extractor,
            sns_clients.clone(),
            config_data,
            dry_run,
            cli.limit,
            cli.debug,
            cli.sensitive,
        )
        .with_ai_generated(cli.ai_generated),
    );

    let scheduled_store = std::sync::Arc::new(scheduled::JsonScheduledPostStore::new(
        "data/scheduled_posts.json",
    ));
    let executor = std::sync::Arc::new(
        scheduled::ScheduledPostExecutor::new(scheduled_store, sns_clients, dry_run)
            .with_retention_hours(retention_hours)
            .with_ai_generated_note(ai_generated_note),
    );

    let mut sched = tokio_cron_scheduler::JobScheduler::new().await?;

    // 1. RSS フィードの定期監視ジョブ（全フィードを対象とし、フィード単位でエラー継続）
    let runner_clone = std::sync::Arc::clone(&runner);
    sched
        .add(tokio_cron_scheduler::Job::new_async(
            "0 * * * * *",
            move |uuid, _| {
                let r = std::sync::Arc::clone(&runner_clone);
                let targets = feeds.clone();
                Box::pin(async move {
                    println!("Cron job triggered (UUID: {}) - Fetching feeds...", uuid);
                    for (feed_url, feed_name) in &targets {
                        match r.run_once(feed_url, feed_name).await {
                            Ok(articles) => {
                                if articles.is_empty() {
                                    println!("[{}] No new articles found.", feed_name);
                                } else {
                                    println!(
                                        "[{}] Processed {} new articles.",
                                        feed_name,
                                        articles.len()
                                    );
                                }
                            }
                            Err(e) => {
                                println!("Error during run_once for '{}': {:?}", feed_name, e);
                            }
                        }
                    }
                })
            },
        )?)
        .await?;

    // 2. 予約投稿の定期実行ジョブ
    let executor_clone = std::sync::Arc::clone(&executor);
    sched
        .add(tokio_cron_scheduler::Job::new_async(
            "0 * * * * *",
            move |uuid, _| {
                let exec = std::sync::Arc::clone(&executor_clone);
                Box::pin(async move {
                    println!(
                        "Cron job triggered (UUID: {}) - Checking scheduled posts...",
                        uuid
                    );
                    if let Err(e) = exec.execute_pending_posts().await {
                        println!("Error executing scheduled posts: {:?}", e);
                    }
                })
            },
        )?)
        .await?;

    sched.start().await?;

    wait_for_shutdown_signal().await;
    let _ = sched.shutdown().await;

    Ok(())
}
