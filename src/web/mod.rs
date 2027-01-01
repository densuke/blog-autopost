pub mod mcp;
pub mod media;
pub mod ratelimit;
pub mod routes;
pub mod session;
pub mod session_store;

use crate::config::Config;
use crate::scheduled::{JsonScheduledPostStore, ScheduledPostExecutor};
use crate::timing::TimingManager;
use axum::{
    Router,
    extract::{DefaultBodyLimit, State},
    routing::{get, post, put},
};
use std::sync::Arc;
use tower_http::cors::CorsLayer;
use tower_http::services::ServeDir;

use std::collections::HashMap;

// アプリケーション全体で共有する状態
pub struct AppState {
    pub config: Config,
    pub timing_manager: TimingManager,
    pub store: Arc<JsonScheduledPostStore>,
    pub config_path: String,
    /// アップロードしたメディアの保存先。
    ///
    /// テストでは一時ディレクトリを指すため、`data/` を汚さない。
    pub upload_dir: std::path::PathBuf,
    /// ログイン済みセッション。鍵はセッションID。
    pub sessions: Arc<tokio::sync::RwLock<HashMap<String, session::Session>>>,
    /// セッションの保存先。再起動をまたいでログイン状態を保つために使う。
    pub session_store: Arc<session_store::JsonSessionStore>,
    /// ログイン試行のレート制限器。
    pub login_rate_limiter: Arc<ratelimit::LoginRateLimiter>,
    /// MCP エンドポイントの認証方針。
    pub mcp_auth_policy: mcp::auth::McpAuthPolicy,
    pub mcp_sessions: Arc<
        tokio::sync::RwLock<HashMap<String, tokio::sync::mpsc::Sender<axum::response::sse::Event>>>,
    >,
    /// 稼働バージョンと更新の有無（Agy #408）。1日1回だけ更新される。
    pub version_status: crate::version_check::SharedVersionStatus,
}

/// アプリケーションのルータを構築する。
///
/// サーバの起動処理(ポートのバインドと待ち受け)とは分離してあり、
/// テストから `tower::ServiceExt::oneshot` を使って本物のハンドラを
/// 直接検証できるようにしている。
pub fn build_router(state: Arc<AppState>) -> Router {
    let cors = build_cors_layer(&state.config);

    // ルーティング設定
    let api_routes = Router::new()
        .route("/version", get(routes::get_version))
        .route("/config", get(routes::get_config))
        .route("/post", post(routes::manual_post))
        .route("/upload", post(routes::upload_media))
        .route("/next-slots", get(routes::get_next_slots))
        .route("/schedules", get(routes::get_schedules))
        .route(
            "/schedules/{id}",
            put(routes::update_schedule).delete(routes::delete_schedule),
        )
        .route("/schedules/{id}/post-now", post(routes::post_now_schedule))
        // 失敗した予約を次の空きスロットへ差し戻す（Agy #412）
        .route("/schedules/{id}/requeue", post(routes::requeue_schedule))
        // Streamable HTTP (2025-03-26 以降)。単一エンドポイントで完結する
        .route(
            "/mcp",
            post(mcp::streamable::mcp_post_handler)
                .get(mcp::streamable::mcp_get_handler)
                .delete(mcp::streamable::mcp_delete_handler),
        )
        // 旧来の HTTP+SSE (2024-11-05)。古いクライアントのために残す
        .route("/mcp/sse", get(mcp::mcp_sse_handler))
        .route("/mcp/message", post(mcp::mcp_message_handler))
        .layer(DefaultBodyLimit::max(10 * 1024 * 1024));
    // 認証は外側の Router に1回だけ掛ける。ここにも掛けると /api/* で
    // ミドルウェアが二重に走る。振り分けは path の判定で足りている。

    Router::new()
        .nest("/api", api_routes)
        .route(
            "/login",
            get(routes::get_login_page).post(routes::login_submit),
        )
        // GET では状態を変えない。GET を残すと <img src="/logout"> だけで
        // 強制ログアウトさせられる (SameSite=Lax は top-level GET を通す)。
        .route("/logout", post(routes::logout))
        .fallback_service(ServeDir::new("static").append_index_html_on_directories(true))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            auth_middleware,
        ))
        .layer(cors)
        .layer(axum::middleware::from_fn(security_headers))
        .with_state(state)
}

/// 画面と API に適用する Content-Security-Policy。
///
/// 読み込み元を同一オリジンに限り、インラインのスクリプトとスタイルを禁止する。
/// `blob:` は添付画像のプレビューに使う。
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'none'; connect-src 'self'; font-src 'self'; object-src 'none'; frame-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'self'";

/// すべてのレスポンスへ共通のセキュリティヘッダを付ける。
///
/// 最外周に置くことで、認証の早期終了や CORS のプリフライトにも付与される。
/// 本文には触れないため、MCP の SSE を妨げない。
async fn security_headers(
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> axum::response::Response {
    use axum::http::{HeaderValue, header};

    let mut response = next.run(req).await;
    let headers = response.headers_mut();
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(CONTENT_SECURITY_POLICY),
    );
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    headers.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    response
}

/// CORS の設定を組み立てる。
///
/// Web UI は同一オリジンから API を呼ぶため、CORS は本来不要である。
/// 何も設定されていない場合はヘッダを返さず、別オリジンのブラウザ
/// ページから API を叩けないようにする。
///
/// 以前は `CorsLayer::permissive()` を無条件に掛けていた。credentials は
/// 許可されないので Cookie は乗らないが、`Authorization` と `X-Api-Key` は
/// wildcard 許可されるため、キーを知っていれば任意のオリジンから叩けた。
///
/// curl やサーバサイドのスクリプトは CORS の対象外なので、この変更の
/// 影響を受けるのは別オリジンのブラウザページだけである。
fn build_cors_layer(config: &Config) -> CorsLayer {
    let configured = config
        .web_auth
        .as_ref()
        .and_then(|a| a.allowed_origins.as_deref())
        .unwrap_or(&[]);

    if configured.is_empty() {
        // 何も許可しない。プリフライトにも許可を返さない
        return CorsLayer::new();
    }

    if configured.iter().any(|o| o == "*") {
        println!("CORS: allowing any origin (web_auth.allowed_origins contains '*')");
        return CorsLayer::permissive();
    }

    let origins: Vec<axum::http::HeaderValue> = configured
        .iter()
        .filter_map(|o| match o.parse::<axum::http::HeaderValue>() {
            Ok(v) => Some(v),
            Err(_) => {
                println!("CORS: ignoring invalid origin: {}", o);
                None
            }
        })
        .collect();

    if origins.is_empty() {
        println!("CORS: no valid origin was configured. Cross-origin requests are rejected");
        return CorsLayer::new();
    }

    println!("CORS: allowing {} configured origin(s)", origins.len());

    // credentials は許可しない。別オリジンから Cookie を使わせると
    // ログイン中のセッションで操作されうるため、API キーでの利用に限る
    CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([
            axum::http::Method::GET,
            axum::http::Method::POST,
            axum::http::Method::PUT,
            axum::http::Method::DELETE,
        ])
        .allow_headers([
            axum::http::header::CONTENT_TYPE,
            axum::http::header::AUTHORIZATION,
            axum::http::HeaderName::from_static("x-api-key"),
            axum::http::HeaderName::from_static("mcp-protocol-version"),
        ])
}

pub async fn start_server(config: Config, config_path: String, port: u16) -> anyhow::Result<()> {
    let timing_manager = TimingManager::new(&config);
    let store = Arc::new(JsonScheduledPostStore::new("data/scheduled_posts.json"));

    // SnsClient のリストを生成 (予約投稿のバックグラウンド実行用)
    let sns_clients = crate::sns::build_clients_from_config(&config);

    // 予約投稿のバックグラウンド実行ループを起動 (30秒間隔)
    let executor = Arc::new(
        ScheduledPostExecutor::new(
            store.clone(),
            sns_clients,
            false, // dry_run
        )
        .with_retention_hours(config.effective_completed_retention_hours())
        .with_ai_generated_note(config.ai_generated_note.clone()),
    );

    let executor_clone = executor.clone();
    tokio::spawn(async move {
        println!("Background scheduled post executor started.");
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            if let Err(e) = executor_clone.execute_pending_posts().await {
                println!("Error executing pending posts in background: {:?}", e);
            }
        }
    });

    // 更新確認（Agy #408）。1日1回で十分なので、起動時に1回 + 以後24時間ごとに確認する。
    // ここでは検知と表示のみを行い、実際の差し替えは行わない（Agy #409 の担当）。
    let version_status = crate::version_check::new_shared_status();
    let version_status_bg = version_status.clone();
    tokio::spawn(async move {
        loop {
            match crate::version_check::refresh(&version_status_bg).await {
                Ok(()) => {
                    let s = version_status_bg.read().await;
                    if s.update_available {
                        println!(
                            "Update available: {} -> {}",
                            s.current,
                            s.latest.as_deref().unwrap_or("?")
                        );
                    }
                }
                // 取得に失敗しても稼働バージョンの表示は維持される。ログに残して継続する。
                Err(e) => println!("Version check failed (continuing): {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(24 * 60 * 60)).await;
        }
    });

    // 前回稼働時のセッションを引き継ぐ。更新のたびに再ログインを強いられるのを避ける。
    let session_store = Arc::new(session_store::JsonSessionStore::new("data/sessions.json"));
    let restored = session_store.load(chrono::Utc::now());
    if !restored.is_empty() {
        println!("Restored {} login session(s) from disk.", restored.len());
    }
    let sessions = Arc::new(tokio::sync::RwLock::new(restored));
    let mcp_sessions = Arc::new(tokio::sync::RwLock::new(HashMap::new()));

    // MCP の認証方針は起動時に一度決め、ログへ残す。
    // Config には extra があるためキー名のタイポは黙って吸われる。
    // どの方針で動いているかを示さないと、設定が効いているか確認できない。
    let mcp_auth_policy = mcp::auth::McpAuthPolicy::from_config(&config);
    println!("{}", mcp_auth_policy.describe());
    if mcp::auth::McpAuthPolicy::keys_are_identical(&config) {
        println!(
            "Warning: mcp.api_key equals web_auth.secret_key. \
             Use a different value so that a leak stays limited to one of them."
        );
    }

    let state = Arc::new(AppState {
        config: config.clone(),
        timing_manager,
        store,
        config_path,
        upload_dir: std::path::PathBuf::from("data/uploads"),
        sessions,
        session_store,
        login_rate_limiter: Arc::new(ratelimit::LoginRateLimiter::from_config(
            config.web_auth.as_ref().and_then(|a| a.login_max_attempts),
            config
                .web_auth
                .as_ref()
                .and_then(|a| a.login_window_seconds),
        )),
        mcp_auth_policy,
        mcp_sessions,
        version_status,
    });

    let app = build_router(state);

    let addr = format!("0.0.0.0:{}", port);
    println!("Web UI listening on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(&addr).await?;
    // 接続元アドレスをハンドラへ渡すため ConnectInfo を有効にする。
    // ログイン試行のレート制限で鍵に使う。
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .await?;

    Ok(())
}

/// 認証なしでアクセスできるパスかどうかを判定する。
///
/// ログイン画面自体と、そこから読み込まれるテーマ関連の共有アセットを許可する。
///
/// `static/` はルータの `ServeDir` がルート直下へ配信するため `/static/...` という
/// URL は存在しない。意図しないパスを開けないよう完全一致のみで判定する。
fn is_public_path(path: &str) -> bool {
    path == "/login" || path == "/theme.js" || path == "/theme.css"
}

/// 現在のセッション一覧をファイルへ書き出す。
///
/// 保存に失敗しても認証は動き続けるため、ログに残すだけで処理を続ける。
/// 失敗した場合に失われるのは「再起動をまたぐ」ことだけで、
/// 稼働中のログイン状態には影響しない。
pub(crate) async fn persist_sessions(state: &Arc<AppState>) {
    let snapshot = state.sessions.read().await.clone();
    if let Err(e) = state.session_store.save(&snapshot) {
        println!("Failed to persist sessions (continuing): {e:?}");
    }
}

/// セッションの検証結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SessionCheck {
    /// 該当のセッションが無いか、期限切れ。
    Invalid,
    /// 有効。期限の延長は不要。
    Valid,
    /// 有効で、期限を延長した。Cookie を打ち直す必要がある。
    Renewed,
}

/// セッションIDが有効かどうかを判定し、必要なら期限を延長する。
///
/// 期限切れのセッションはその場で取り除く。全件の掃除はログイン時に行うが、
/// 提示された分だけでも即座に消しておくことで、期限切れのIDが
/// 残り続けるのを防ぐ。
///
/// 残りが有効期間の半分を切っていれば期限を延長する。使い続けている限り
/// 切れないようにするためで、放置されたセッションは従来どおり期限を迎える。
async fn verify_session(state: &Arc<AppState>, session_id: &str) -> SessionCheck {
    let now = chrono::Utc::now();
    let ttl_hours = state
        .config
        .web_auth
        .as_ref()
        .map(|a| a.effective_session_ttl_hours())
        .unwrap_or(session::DEFAULT_SESSION_TTL_HOURS);

    {
        let sessions = state.sessions.read().await;
        match sessions.get(session_id) {
            None => return SessionCheck::Invalid,
            // 延長がいらない大多数のリクエストは読みロックだけで済ませる
            Some(s) if !s.is_expired(now) && !s.should_renew(now, ttl_hours) => {
                return SessionCheck::Valid;
            }
            Some(_) => {}
        }
    }

    // ここへ来るのは期限切れか、延長が必要なときだけ
    let mut sessions = state.sessions.write().await;
    match sessions.get_mut(session_id) {
        // ロックを取り直す間に消えている場合がある
        None => SessionCheck::Invalid,
        Some(s) if s.is_expired(now) => {
            sessions.remove(session_id);
            SessionCheck::Invalid
        }
        Some(s) => {
            s.renew(now, ttl_hours);
            SessionCheck::Renewed
        }
    }
}

// 認証確認ミドルウェア
async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    req: axum::http::Request<axum::body::Body>,
    next: axum::middleware::Next,
) -> Result<axum::response::Response, axum::http::StatusCode> {
    let path = req.uri().path();

    if is_public_path(path) {
        return Ok(next.run(req).await);
    }

    // MCP は専用の方針で認証する。Cookie セッションは受け付けず、
    // 失敗は常に 401 を返す(ログイン画面へ飛ばさない)。
    if mcp::auth::is_mcp_path(path) {
        let accepted = mcp::auth::presented_key(req.headers())
            .is_some_and(|key| state.mcp_auth_policy.accepts(key));
        return if accepted {
            Ok(next.run(req).await)
        } else {
            Err(axum::http::StatusCode::UNAUTHORIZED)
        };
    }

    let mut authenticated = false;

    // 1. APIキー (Bearerトークン or X-Api-Key) による認証のチェック
    //
    // 比較は定時間で行う。単純な == だと一致した先頭バイト数が
    // 処理時間の差として漏れ、キーを1バイトずつ推測されうる。
    if let Some(auth_header) = req.headers().get(axum::http::header::AUTHORIZATION)
        && let Ok(auth_str) = auth_header.to_str()
        && let Some(token) = auth_str.strip_prefix("Bearer ")
        && let Some(ref config_auth) = state.config.web_auth
        && let Some(ref secret) = config_auth.secret_key
        && session::constant_time_eq(token, secret)
    {
        authenticated = true;
    }

    if !authenticated
        && let Some(api_key_header) = req.headers().get("X-Api-Key")
        && let Ok(api_key) = api_key_header.to_str()
        && let Some(ref config_auth) = state.config.web_auth
        && let Some(ref secret) = config_auth.secret_key
        && session::constant_time_eq(api_key, secret)
    {
        authenticated = true;
    }

    // 2. Cookieセッションによる認証のチェック
    //
    // 延長が起きたときは Cookie の Max-Age も伸ばす必要がある。
    // レスポンスへ載せる値をここで組み立てておく。
    let mut renewed_cookie: Option<String> = None;

    let presented_session_id = req
        .headers()
        .get(axum::http::header::COOKIE)
        .and_then(|v| v.to_str().ok())
        .and_then(session::extract_session_id)
        .map(|id| id.to_string());

    if !authenticated && let Some(session_id) = presented_session_id {
        match verify_session(&state, &session_id).await {
            SessionCheck::Invalid => {}
            SessionCheck::Valid => authenticated = true,
            SessionCheck::Renewed => {
                authenticated = true;

                let ttl_hours = state
                    .config
                    .web_auth
                    .as_ref()
                    .map(|a| a.effective_session_ttl_hours())
                    .unwrap_or(session::DEFAULT_SESSION_TTL_HOURS);
                let secure = session::CookieSecure::from_config(
                    state
                        .config
                        .web_auth
                        .as_ref()
                        .and_then(|a| a.cookie_secure.as_deref()),
                )
                .should_set(session::is_https_request(req.headers(), req.uri()));

                renewed_cookie = Some(session::build_session_cookie(
                    &session_id,
                    ttl_hours,
                    secure,
                ));
                persist_sessions(&state).await;
            }
        }
    }

    if authenticated {
        let mut response = next.run(req).await;
        if let Some(cookie) = renewed_cookie
            && let Ok(value) = axum::http::HeaderValue::from_str(&cookie)
        {
            response
                .headers_mut()
                .append(axum::http::header::SET_COOKIE, value);
        }
        Ok(response)
    } else {
        if path.starts_with("/api/") {
            Err(axum::http::StatusCode::UNAUTHORIZED)
        } else {
            let response = axum::response::Response::builder()
                .status(axum::http::StatusCode::SEE_OTHER)
                .header(axum::http::header::LOCATION, "/login")
                .body(axum::body::Body::empty())
                .unwrap();
            Ok(response)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::WebAuthConfig;
    use axum::{
        Router,
        body::Body,
        http::{Request, StatusCode},
    };
    use tower::ServiceExt; // for oneshot

    #[test]
    fn test_is_public_path() {
        // ログイン画面と、そこから読み込む共有アセットは認証不要
        assert!(is_public_path("/login"));
        assert!(is_public_path("/theme.js"));
        assert!(is_public_path("/theme.css"));

        // それ以外は認証が必要
        assert!(!is_public_path("/"));
        assert!(!is_public_path("/index.html"));
        assert!(!is_public_path("/api/config"));
        assert!(!is_public_path("/app.js"));
        assert!(!is_public_path("/core.js"));
        assert!(!is_public_path("/dashboard.css"));
        assert!(!is_public_path("/login.html"));

        // ServeDir はルート直下へ配信するため /static/... は存在しない。
        // 前方一致で余計なパスを開けていないことを確認する
        assert!(!is_public_path("/static/app.css"));
        assert!(!is_public_path("/theme.js.map"));
        assert!(!is_public_path("/login/extra"));
    }

    pub(crate) const TEST_USERNAME: &str = "admin";
    pub(crate) const TEST_PASSWORD: &str = "password";

    /// テスト用の一時作業領域とアプリケーション状態。
    ///
    /// `TempDir` はドロップ時に実体ごと削除されるため、テスト終了まで
    /// 保持し続ける必要がある。
    pub(crate) struct TestApp {
        _dir: tempfile::TempDir,
        pub state: Arc<AppState>,
        pub router: Router,
    }

    /// 本物のルータを備えたテスト環境を作る。
    ///
    /// ダミーハンドラではなく `build_router` を使うため、`routes` 配下の
    /// 実装がそのまま検証対象になる。予約投稿の保存先は一時ディレクトリへ
    /// 向けており、実際の `data/` には触れない。
    pub(crate) fn setup_test_app(secret_key: Option<String>) -> TestApp {
        setup_test_app_with_config(secret_key, |_| {})
    }

    /// 設定を調整できる版のテスト環境。
    pub(crate) fn setup_test_app_with_config(
        secret_key: Option<String>,
        customize: impl FnOnce(&mut Config),
    ) -> TestApp {
        let dir = tempfile::TempDir::new().expect("一時ディレクトリの作成に失敗");

        let mut config = Config {
            announcement_text: None,
            ai_generated_note: None,
            blog: None,
            sns: vec![],
            templates: HashMap::new(),
            default_allowed_timings: None,
            allowed_timings_tolerance_minutes: None,
            allowed_timings: None,
            scheduled_posts: None,
            web_auth: Some(WebAuthConfig {
                username: TEST_USERNAME.to_string(),
                // テストの実行時間を抑えるためコストを最低にしてハッシュ化する
                password: bcrypt::hash(TEST_PASSWORD, 4).expect("ハッシュ化に失敗"),
                secret_key,
                session_ttl_hours: None,
                cookie_secure: None,
                login_max_attempts: None,
                login_window_seconds: None,
                allowed_origins: None,
            }),
            mcp: None,
            extra: HashMap::new(),
        };
        customize(&mut config);

        // config を move する前に必要な値を取り出しておく
        let config_login_max_attempts = config.web_auth.as_ref().and_then(|a| a.login_max_attempts);
        let config_login_window_seconds = config
            .web_auth
            .as_ref()
            .and_then(|a| a.login_window_seconds);
        let mcp_auth_policy = mcp::auth::McpAuthPolicy::from_config(&config);

        let timing_manager = TimingManager::new(&config);
        let store = Arc::new(JsonScheduledPostStore::new(
            dir.path().join("scheduled_posts.json"),
        ));
        let sessions = Arc::new(tokio::sync::RwLock::new(HashMap::new()));
        let mcp_sessions = Arc::new(tokio::sync::RwLock::new(HashMap::new()));
        // セッションの保存先も一時ディレクトリへ向け、実際の data/ には触れない
        let session_store = Arc::new(session_store::JsonSessionStore::new(
            dir.path().join("sessions.json"),
        ));

        let state = Arc::new(AppState {
            config,
            timing_manager,
            store,
            config_path: dir.path().join("config.yml").to_string_lossy().into_owned(),
            upload_dir: dir.path().join("uploads"),
            sessions,
            session_store,
            login_rate_limiter: Arc::new(ratelimit::LoginRateLimiter::from_config(
                config_login_max_attempts,
                config_login_window_seconds,
            )),
            mcp_auth_policy,
            mcp_sessions,
            // テストでは外部 API を叩かない。未確認状態のまま扱う（Agy #408）
            version_status: crate::version_check::new_shared_status(),
        });

        let router = build_router(state.clone());

        TestApp {
            _dir: dir,
            state,
            router,
        }
    }

    /// 旧来の呼び出し形に合わせたヘルパー。
    async fn setup_test_router(secret_key: Option<String>) -> (Router, Arc<AppState>) {
        let app = setup_test_app(secret_key);
        // TestApp をここで落とすと一時ディレクトリが消えるため、
        // 使い捨ての用途に限定する(認証ミドルウェアの検証のみ)。
        let TestApp { state, router, .. } = app;
        (router, state)
    }

    #[tokio::test]
    async fn test_auth_middleware_no_auth_api() {
        let (app, _) = setup_test_router(Some("my-secret-token".to_string())).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn test_auth_middleware_no_auth_web_redirect() {
        let (app, _) = setup_test_router(Some("my-secret-token".to_string())).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/some-page")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert_eq!(
            response
                .headers()
                .get(axum::http::header::LOCATION)
                .unwrap(),
            "/login"
        );
    }

    #[tokio::test]
    async fn test_auth_middleware_bearer_token_success() {
        let (app, _) = setup_test_router(Some("my-secret-token".to_string())).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header(axum::http::header::AUTHORIZATION, "Bearer my-secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_auth_middleware_x_api_key_success() {
        let (app, _) = setup_test_router(Some("my-secret-token".to_string())).await;

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header("X-Api-Key", "my-secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    #[tokio::test]
    async fn test_auth_middleware_cookie_session_success() {
        let (app, state) = setup_test_router(Some("my-secret-token".to_string())).await;

        // セッションを登録
        {
            let mut sessions = state.sessions.write().await;
            sessions.insert(
                "my-session-id".to_string(),
                session::Session::new("admin".to_string(), 24),
            );
        }

        let response = app
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header(axum::http::header::COOKIE, "session_id=my-session-id")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
    }

    // --- セッションの自動延長 ---

    /// 応答の `Set-Cookie` のうち、セッション Cookie の値を取り出す。
    fn session_set_cookie(response: &axum::response::Response) -> Option<String> {
        response
            .headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find(|v| v.starts_with("session_id="))
            .map(|v| v.to_string())
    }

    /// 期限に余裕があるうちは Cookie を打ち直さない。
    #[tokio::test]
    async fn 残りが十分なセッションは延長しない() {
        let app = setup_test_app(Some("my-secret-token".to_string()));
        let created = chrono::Utc::now();

        {
            let mut sessions = app.state.sessions.write().await;
            sessions.insert(
                "fresh".to_string(),
                session::Session::with_created_at("admin".to_string(), 24, created),
            );
        }

        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header(axum::http::header::COOKIE, "session_id=fresh")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(session_set_cookie(&response), None);

        // 期限そのものも動かない
        let sessions = app.state.sessions.read().await;
        assert_eq!(
            sessions.get("fresh").expect("残っている").expires_at,
            created + chrono::Duration::hours(24)
        );
    }

    /// 残りが半分を切ったセッションは期限が延び、Cookie も打ち直される。
    #[tokio::test]
    async fn 残りが少ないセッションは延長される() {
        let app = setup_test_app(Some("my-secret-token".to_string()));
        // 発行から 20 時間が経ち、残り 4 時間の状態を作る
        let created = chrono::Utc::now() - chrono::Duration::hours(20);

        {
            let mut sessions = app.state.sessions.write().await;
            sessions.insert(
                "aging".to_string(),
                session::Session::with_created_at("admin".to_string(), 24, created),
            );
        }

        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header(axum::http::header::COOKIE, "session_id=aging")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let cookie = session_set_cookie(&response).expect("Cookie を打ち直す");
        assert!(cookie.contains("session_id=aging"));
        assert!(cookie.contains("Max-Age=86400"));

        // サーバ側の期限も伸びている
        let sessions = app.state.sessions.read().await;
        let renewed = sessions.get("aging").expect("残っている");
        assert!(renewed.expires_at > created + chrono::Duration::hours(24));
        // 発行時刻は据え置き
        assert_eq!(renewed.created_at, created);
    }

    /// 期限切れのセッションは延長されず、取り除かれる。
    #[tokio::test]
    async fn 期限切れのセッションは延長されず取り除かれる() {
        let app = setup_test_app(Some("my-secret-token".to_string()));
        let created = chrono::Utc::now() - chrono::Duration::hours(30);

        {
            let mut sessions = app.state.sessions.write().await;
            sessions.insert(
                "expired".to_string(),
                session::Session::with_created_at("admin".to_string(), 24, created),
            );
        }

        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header(axum::http::header::COOKIE, "session_id=expired")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(session_set_cookie(&response), None);
        assert!(app.state.sessions.read().await.is_empty());
    }

    /// 延長したセッションはファイルへも書き出される。
    #[tokio::test]
    async fn 延長したセッションはファイルへ保存される() {
        let app = setup_test_app(Some("my-secret-token".to_string()));
        let created = chrono::Utc::now() - chrono::Duration::hours(20);

        {
            let mut sessions = app.state.sessions.write().await;
            sessions.insert(
                "aging".to_string(),
                session::Session::with_created_at("admin".to_string(), 24, created),
            );
        }

        let _ = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header(axum::http::header::COOKIE, "session_id=aging")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let persisted = app.state.session_store.load(chrono::Utc::now());
        assert!(persisted.contains_key("aging"));
    }

    // --- CORS ---

    /// プリフライト要求を組み立てる。
    fn preflight(origin: &str) -> Request<Body> {
        Request::builder()
            .method("OPTIONS")
            .uri("/api/config")
            .header(axum::http::header::ORIGIN, origin)
            .header(axum::http::header::ACCESS_CONTROL_REQUEST_METHOD, "GET")
            .body(Body::empty())
            .unwrap()
    }

    /// 応答の `Access-Control-Allow-Origin` を取り出す。
    fn allow_origin(response: &axum::response::Response) -> Option<String> {
        response
            .headers()
            .get(axum::http::header::ACCESS_CONTROL_ALLOW_ORIGIN)
            .and_then(|v| v.to_str().ok())
            .map(|s| s.to_string())
    }

    /// 未設定なら CORS を許可しない。
    #[tokio::test]
    async fn corsは未設定なら許可しない() {
        let app = setup_test_app(Some("my-secret-token".to_string()));

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://evil.example.com"))
            .await
            .unwrap();

        // 以前は permissive で、キーを知っていれば任意のオリジンから叩けた
        assert_eq!(allow_origin(&response), None);
    }

    /// 未設定でも同一オリジンの通常リクエストは通る。
    #[tokio::test]
    async fn cors未設定でも通常のリクエストは通る() {
        let app = setup_test_app(Some("my-secret-token".to_string()));

        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/config")
                    .header("X-Api-Key", "my-secret-token")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Web UI は同一オリジンで動くため CORS の設定に影響されない
        assert_eq!(response.status(), StatusCode::OK);
    }

    /// 許可したオリジンにはヘッダを返す。
    #[tokio::test]
    async fn 許可したオリジンにはcorsヘッダを返す() {
        let app = setup_test_app_with_config(Some("my-secret-token".to_string()), |config| {
            if let Some(ref mut auth) = config.web_auth {
                auth.allowed_origins = Some(vec!["https://ui.example.com".to_string()]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://ui.example.com"))
            .await
            .unwrap();

        assert_eq!(
            allow_origin(&response).as_deref(),
            Some("https://ui.example.com")
        );
    }

    /// 許可リストに無いオリジンにはヘッダを返さない。
    #[tokio::test]
    async fn 許可リスト外のオリジンにはcorsヘッダを返さない() {
        let app = setup_test_app_with_config(Some("my-secret-token".to_string()), |config| {
            if let Some(ref mut auth) = config.web_auth {
                auth.allowed_origins = Some(vec!["https://ui.example.com".to_string()]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://evil.example.com"))
            .await
            .unwrap();

        assert_eq!(allow_origin(&response), None);
    }

    /// ワイルドカードを設定すると任意のオリジンを許可する。
    #[tokio::test]
    async fn corsのワイルドカードは任意のオリジンを許可する() {
        let app = setup_test_app_with_config(Some("my-secret-token".to_string()), |config| {
            if let Some(ref mut auth) = config.web_auth {
                auth.allowed_origins = Some(vec!["*".to_string()]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://anything.example.com"))
            .await
            .unwrap();

        assert!(allow_origin(&response).is_some());
    }

    /// 空のリストは未設定として扱う。
    #[tokio::test]
    async fn corsの空リストは未設定と同じ扱いにする() {
        let app = setup_test_app_with_config(Some("my-secret-token".to_string()), |config| {
            if let Some(ref mut auth) = config.web_auth {
                auth.allowed_origins = Some(vec![]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://evil.example.com"))
            .await
            .unwrap();

        assert_eq!(allow_origin(&response), None);
    }

    /// 解釈できないオリジンだけを設定した場合も許可しない。
    #[tokio::test]
    async fn 不正なオリジンだけならcorsを許可しない() {
        let app = setup_test_app_with_config(Some("my-secret-token".to_string()), |config| {
            if let Some(ref mut auth) = config.web_auth {
                // ヘッダ値にできない文字を含む
                auth.allowed_origins = Some(vec!["https://ui.example.com\n".to_string()]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://ui.example.com"))
            .await
            .unwrap();

        assert_eq!(allow_origin(&response), None);
    }

    /// 別オリジンからの Cookie 利用は許可しない。
    #[tokio::test]
    async fn corsはcredentialsを許可しない() {
        let app = setup_test_app_with_config(Some("my-secret-token".to_string()), |config| {
            if let Some(ref mut auth) = config.web_auth {
                auth.allowed_origins = Some(vec!["https://ui.example.com".to_string()]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://ui.example.com"))
            .await
            .unwrap();

        // 別オリジンからログイン中のセッションで操作されるのを防ぐ
        assert!(
            response
                .headers()
                .get(axum::http::header::ACCESS_CONTROL_ALLOW_CREDENTIALS)
                .is_none()
        );
    }

    /// 更新確認 API は、外部 API を一度も叩けていなくても稼働バージョンを返す（Agy #408）。
    ///
    /// GitHub API の失敗やレート制限で画面が壊れないことの担保。
    #[tokio::test]
    async fn 更新確認apiは未確認でも稼働バージョンを返す() {
        let app = setup_test_app(Some("my-secret-token".to_string()));

        // 認証を通す（更新確認 API も他の API と同じく認証配下にある）
        {
            let mut sessions = app.state.sessions.write().await;
            sessions.insert(
                "my-session-id".to_string(),
                session::Session::new("admin".to_string(), 24),
            );
        }

        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .uri("/api/version")
                    .header(axum::http::header::COOKIE, "session_id=my-session-id")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);

        let body = axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap();
        let v: serde_json::Value = serde_json::from_slice(&body).unwrap();

        assert_eq!(
            v["current"].as_str().unwrap(),
            crate::version_check::current_version(),
            "稼働バージョンが返らなければ画面に何も出せない"
        );
        // 未確認の状態では更新ありと誤表示しないこと
        assert!(!v["update_available"].as_bool().unwrap());
        assert!(v["latest"].is_null());
        assert!(v["checked_at"].is_null());
    }

    // --- セキュリティヘッダ ---

    const JS_MIMES: &[&str] = &["text/javascript", "application/javascript"];
    const CSS_MIMES: &[&str] = &["text/css"];
    const HTML_MIMES: &[&str] = &["text/html"];

    /// 共通の4ヘッダを値の完全一致で照合する。
    fn assert_security_headers(response: &axum::response::Response, label: &str) {
        let expected = [
            (
                "content-security-policy",
                "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' blob:; \
                 media-src 'none'; connect-src 'self'; font-src 'self'; object-src 'none'; \
                 frame-src 'none'; frame-ancestors 'none'; form-action 'self'; base-uri 'self'",
            ),
            ("x-content-type-options", "nosniff"),
            ("x-frame-options", "DENY"),
            ("referrer-policy", "same-origin"),
        ];
        for (name, value) in expected {
            let actual: Vec<_> = response.headers().get_all(name).iter().collect();
            assert_eq!(actual, [value], "{label}: {name}");
        }
    }

    /// `Content-Type` が候補のいずれかであることを確認する。
    fn assert_mime(response: &axum::response::Response, allowed: &[&str], label: &str) {
        let content_type = response
            .headers()
            .get(axum::http::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default();
        let mime = content_type.split(';').next().unwrap_or_default().trim();
        assert!(allowed.contains(&mime), "{label}: {content_type}");
    }

    async fn get_path(app: &TestApp, path: &str, cookie: Option<&str>) -> axum::response::Response {
        let mut builder = Request::builder().uri(path);
        if let Some(cookie) = cookie {
            builder = builder.header(axum::http::header::COOKIE, cookie);
        }
        app.router
            .clone()
            .oneshot(builder.body(Body::empty()).unwrap())
            .await
            .unwrap()
    }

    #[tokio::test]
    async fn ログイン画面は未認証でもセキュリティヘッダ付きで返る() {
        let app = setup_test_app(None);

        let response = get_path(&app, "/login", None).await;

        assert_eq!(response.status(), StatusCode::OK);
        assert_mime(&response, HTML_MIMES, "/login");
        assert_security_headers(&response, "/login");
    }

    #[tokio::test]
    async fn 公開アセットは未認証でもセキュリティヘッダ付きで返る() {
        let app = setup_test_app(None);

        for (path, mimes) in [("/theme.js", JS_MIMES), ("/theme.css", CSS_MIMES)] {
            let response = get_path(&app, path, None).await;

            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_mime(&response, mimes, path);
            assert_security_headers(&response, path);
        }
    }

    #[tokio::test]
    async fn 保護された画面とアセットは未認証だとログインへ転送する() {
        let app = setup_test_app(None);

        for path in [
            "/",
            "/index.html",
            "/login.html",
            "/dashboard.css",
            "/core.js",
            "/ui.js",
            "/app.js",
            "/compose.js",
            "/schedules.js",
            "/edit.js",
        ] {
            let response = get_path(&app, path, None).await;

            assert_eq!(response.status(), StatusCode::SEE_OTHER, "{path}");
            assert_eq!(
                response.headers()[axum::http::header::LOCATION],
                "/login",
                "{path}"
            );
            assert_security_headers(&response, path);
        }
    }

    #[tokio::test]
    async fn 認証済みなら画面と全アセットがセキュリティヘッダ付きで返る() {
        let app = setup_test_app(None);
        app.state.sessions.write().await.insert(
            "my-session-id".to_string(),
            session::Session::new("admin".to_string(), 24),
        );

        for (path, mimes) in [
            ("/", HTML_MIMES),
            ("/theme.css", CSS_MIMES),
            ("/dashboard.css", CSS_MIMES),
            ("/theme.js", JS_MIMES),
            ("/core.js", JS_MIMES),
            ("/ui.js", JS_MIMES),
            ("/app.js", JS_MIMES),
            ("/compose.js", JS_MIMES),
            ("/schedules.js", JS_MIMES),
            ("/edit.js", JS_MIMES),
        ] {
            let response = get_path(&app, path, Some("session_id=my-session-id")).await;

            assert_eq!(response.status(), StatusCode::OK, "{path}");
            assert_mime(&response, mimes, path);
            assert_security_headers(&response, path);
        }
    }

    #[tokio::test]
    async fn 未認証のapiは401のままセキュリティヘッダが付く() {
        let app = setup_test_app(None);

        let response = get_path(&app, "/api/config", None).await;

        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        assert_security_headers(&response, "/api/config");
    }

    #[tokio::test]
    async fn ログイン成功の応答はcookieとセキュリティヘッダが共存する() {
        let app = setup_test_app(None);

        let response = app
            .router
            .clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/login")
                    .header(
                        axum::http::header::CONTENT_TYPE,
                        "application/x-www-form-urlencoded",
                    )
                    .body(Body::from(format!(
                        "username={TEST_USERNAME}&password={TEST_PASSWORD}"
                    )))
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::SEE_OTHER);
        assert!(session_set_cookie(&response).is_some());
        assert_security_headers(&response, "POST /login");
    }

    #[tokio::test]
    async fn プリフライトの応答はcorsとセキュリティヘッダが共存する() {
        let app = setup_test_app_with_config(None, |config| {
            if let Some(ref mut auth) = config.web_auth {
                auth.allowed_origins = Some(vec!["https://ui.example.com".to_string()]);
            }
        });

        let response = app
            .router
            .clone()
            .oneshot(preflight("https://ui.example.com"))
            .await
            .unwrap();

        assert_eq!(
            allow_origin(&response).as_deref(),
            Some("https://ui.example.com")
        );
        assert_security_headers(&response, "OPTIONS /api/config");
    }
}
