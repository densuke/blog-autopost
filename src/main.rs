use anyhow::Context;
use blog_autopost_rs::config::{self, parse_config};
use clap::Parser;
use std::fs;
use std::io::ErrorKind;

mod cli;
mod commands;

use cli::Cli;

/// SIGPIPE をデフォルト(プロセス終了)に戻す。
///
/// Rust は既定で SIGPIPE を無視するため、`blog-autopost-rs check | head` の
/// ように出力先パイプが途中で閉じると、以降の write が EPIPE を返し、
/// `println!` がそれを unwrap して panic する。ここで既定挙動へ戻すことで、
/// パイプ切断時は静かに終了するようにする。
#[cfg(unix)]
fn reset_sigpipe() {
    // SAFETY: プログラム起動直後に一度だけ呼び、既定のシグナル動作へ戻すのみ。
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
}

#[cfg(not(unix))]
fn reset_sigpipe() {}

/// 設定ファイルを読み込む。存在しない場合のみ空の設定にフォールバックし、
/// 読み込みエラーや YAML 構文エラーは黙殺せずエラーとして返す。
fn load_config(path: &str) -> anyhow::Result<config::Config> {
    let config_content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            return Ok(config::Config {
                announcement_text: None,
                ai_generated_note: None,
                blog: None,
                sns: vec![],
                templates: Default::default(),
                default_allowed_timings: None,
                allowed_timings_tolerance_minutes: None,
                allowed_timings: None,
                scheduled_posts: None,
                web_auth: None,
                mcp: None,
                extra: Default::default(),
            });
        }
        Err(e) => {
            return Err(e).with_context(|| format!("設定ファイルの読み込みに失敗しました: {path}"));
        }
    };

    parse_config(&config_content)
        .with_context(|| format!("設定ファイルの解析に失敗しました: {path}"))
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    reset_sigpipe();

    let mut cli = Cli::parse();

    // config.ymlの読み込み
    let config_data = load_config(&cli.config)?;

    if cli.list_sns {
        commands::list_sns(&config_data);
        return Ok(());
    }

    if cli.list_feeds {
        commands::list_feeds(&config_data);
        return Ok(());
    }

    // サブコマンドを取り出す。指定が無い場合はヘルプを表示して終了する。
    let command = match cli.command.take() {
        Some(cmd) => cmd,
        None => {
            use clap::CommandFactory;
            Cli::command().print_help()?;
            println!();
            return Ok(());
        }
    };

    commands::run_command(command, config_data, &cli).await
}
