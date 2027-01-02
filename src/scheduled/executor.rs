use crate::scheduled::compat;
use crate::scheduled::store::JsonScheduledPostStore;
use crate::sns::models::PostContent;
use crate::sns::traits::SnsClient;
use anyhow::Result;
use chrono::Local;
use std::sync::Arc;

pub struct ScheduledPostExecutor {
    store: Arc<JsonScheduledPostStore>,
    sns_clients: Vec<Arc<dyn SnsClient + Send + Sync>>,
    dry_run: bool,
    retention_hours: f64,
    ai_generated_note: Option<String>,
}

impl ScheduledPostExecutor {
    pub fn new(
        store: Arc<JsonScheduledPostStore>,
        sns_clients: Vec<Arc<dyn SnsClient + Send + Sync>>,
        dry_run: bool,
    ) -> Self {
        Self {
            store,
            sns_clients,
            dry_run,
            retention_hours: 24.0,
            ai_generated_note: None,
        }
    }

    /// 完了済み予約の保持期間（時間）を設定する。
    ///
    /// 非有限値や 0 以下の値が渡された場合は既定の 24.0 時間へ戻す。
    pub fn with_retention_hours(mut self, hours: f64) -> Self {
        self.retention_hours = if hours.is_finite() && hours > 0.0 {
            hours
        } else {
            24.0
        };
        self
    }

    /// AI生成ポストに付与するカスタム注記テキストを設定する。
    pub fn with_ai_generated_note(mut self, note: Option<String>) -> Self {
        self.ai_generated_note = note;
        self
    }

    pub async fn execute_pending_posts(&self) -> Result<()> {
        let now = Local::now();
        let posts = self.store.get_all_posts().await?;

        // 実行対象の投稿をフィルタリング
        // "予約済み" かつ scheduled_at <= now
        // 旧語彙(Python版)が紛れていても取り違えないよう正規化を通す（Agy #366）
        let pending_posts: Vec<_> = posts
            .into_iter()
            .filter(|p| compat::is_pending(&p.status) && p.scheduled_at <= now)
            .collect();

        for mut post in pending_posts {
            println!(
                "Executing scheduled post: ID={}, ScheduledAt={}",
                post.id, post.scheduled_at
            );

            // target_sns の各 SNS クライアントへ送信
            let mut failed_sns = Vec::new();
            let mut success_sns = Vec::new();

            for target in &post.target_sns {
                let client = self.sns_clients.iter().find(|c| c.account_name() == target);
                match client {
                    Some(client) => {
                        let mut image_url = None;
                        let mut media_paths = Vec::new();
                        for file in &post.media_files {
                            if file.starts_with("http://") || file.starts_with("https://") {
                                if image_url.is_none() {
                                    image_url = Some(file.clone());
                                }
                            } else {
                                media_paths.push(file.clone());
                            }
                        }
                        let media_paths_opt = if media_paths.is_empty() {
                            None
                        } else {
                            Some(media_paths)
                        };

                        let content = PostContent {
                            text: post.content.clone(),
                            image_url,
                            media_paths: media_paths_opt,
                            link_url: post.link_url.clone(),
                            sensitive: post.sensitive,
                            ai_generated: post.ai_generated,
                            ai_generated_note: self.ai_generated_note.clone(),
                        };

                        if self.dry_run {
                            println!("[DRY RUN] Would post to {}: {:?}", target, content);
                            success_sns.push(target.clone());
                        } else {
                            match client.post(&content).await {
                                Ok(res) => {
                                    if res.success {
                                        success_sns.push(target.clone());
                                    } else {
                                        let err = res
                                            .error_message
                                            .unwrap_or_else(|| "Unknown error".to_string());
                                        println!("Failed to post to {}: {}", target, err);
                                        failed_sns.push((target.clone(), err));
                                    }
                                }
                                Err(e) => {
                                    println!("Error posting to {}: {:?}", target, e);
                                    failed_sns.push((target.clone(), format!("{:?}", e)));
                                }
                            }
                        }
                    }
                    None => {
                        let err = format!("SnsClient not found for target: {}", target);
                        println!("{}", err);
                        failed_sns.push((target.clone(), err));
                    }
                }
            }

            // ドライランで状態を変えると、本番で投稿されなくなる
            if self.dry_run {
                continue;
            }

            // ステータスの更新
            let now_updated = Local::now();
            post.updated_at = now_updated;
            if failed_sns.is_empty() {
                post.status = "投稿済み".to_string();
                post.error_message = None;
            } else {
                post.status = "失敗".to_string();
                let errors: Vec<String> = failed_sns
                    .into_iter()
                    .map(|(sns, err)| format!("{}: {}", sns, err))
                    .collect();
                post.error_message = Some(errors.join("; "));
            }

            let post_id = post.id.clone();
            self.store.update_post(&post_id, post).await?;
        }

        if self.dry_run {
            return Ok(());
        }

        // クリーンアップ：設定された保持期間以上経過した完了投稿を削除
        // "投稿済み" だけを見ると、Python 版が残した "投稿完了" / "実行済み" / "スキップ" の
        // レコードが永久に掃除されずに残り続ける。終端ステータスをまとめて対象にする（Agy #366）
        let retention_secs = (self.retention_hours * 3600.0).round() as i64;
        let cleanup_cutoff = now - chrono::Duration::seconds(retention_secs);
        match self
            .store
            .delete_posts_older_than(cleanup_cutoff, Some(compat::terminal_statuses()))
            .await
        {
            Ok(count) => {
                if count > 0 {
                    println!("Cleaned up {} old scheduled posts.", count);
                }
            }
            Err(e) => {
                println!("Error cleaning up old scheduled posts: {:?}", e);
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scheduled::models::ScheduledPost;
    use crate::scheduled::store::JsonScheduledPostStore;
    use crate::sns::models::PostResult;
    use async_trait::async_trait;
    use chrono::{Duration, Local};
    use tempfile::NamedTempFile;

    /// モックの応答パターン。
    #[derive(Clone, Copy)]
    enum MockBehavior {
        /// 投稿に成功する
        Success,
        /// 投稿は届いたが失敗した(success:false)
        Failure,
        /// 送信そのものが Err になる
        Error,
    }

    struct MockSnsClient {
        name: String,
        account_name: String,
        behavior: MockBehavior,
        /// 受け取った投稿内容を記録する
        received: std::sync::Mutex<Vec<PostContent>>,
    }

    impl MockSnsClient {
        fn new(account_name: &str, behavior: MockBehavior) -> Self {
            Self {
                name: "mock".to_string(),
                account_name: account_name.to_string(),
                behavior,
                received: std::sync::Mutex::new(Vec::new()),
            }
        }

        fn success(account_name: &str) -> Self {
            Self::new(account_name, MockBehavior::Success)
        }
    }

    #[async_trait]
    impl SnsClient for MockSnsClient {
        fn name(&self) -> &str {
            &self.name
        }

        fn account_name(&self) -> &str {
            &self.account_name
        }

        async fn post(&self, content: &PostContent) -> Result<PostResult> {
            self.received.lock().unwrap().push(content.clone());
            match self.behavior {
                MockBehavior::Success => Ok(PostResult {
                    success: true,
                    post_id: Some("mock_post_id".to_string()),
                    error_message: None,
                }),
                MockBehavior::Failure => Ok(PostResult {
                    success: false,
                    post_id: None,
                    error_message: Some("投稿が拒否されました".to_string()),
                }),
                MockBehavior::Error => Err(anyhow::anyhow!("送信中にネットワークエラー")),
            }
        }

        fn max_characters(&self) -> usize {
            140
        }
    }

    /// 一時ファイル上のストアを作る。NamedTempFile は戻り値で保持すること。
    fn temp_store() -> (Arc<JsonScheduledPostStore>, NamedTempFile) {
        let temp_file = NamedTempFile::new().unwrap();
        let store = Arc::new(JsonScheduledPostStore::new(temp_file.path()));
        (store, temp_file)
    }

    /// 実行対象となる過去日時の予約を1件作る。
    async fn seed_due_post(
        store: &JsonScheduledPostStore,
        content: &str,
        targets: Vec<String>,
    ) -> ScheduledPost {
        let post = ScheduledPost::new(
            content.to_string(),
            Local::now() - Duration::minutes(5),
            vec![],
            targets,
        );
        store.create_post(post).await.unwrap()
    }

    #[tokio::test]
    async fn test_executor_executes_pending_posts() {
        let temp_file = NamedTempFile::new().unwrap();
        let store = Arc::new(JsonScheduledPostStore::new(temp_file.path()));

        // 過去の投稿（実行対象）
        let now = Local::now();
        let old_time = now - Duration::minutes(5);
        let post1 = ScheduledPost::new(
            "テスト投稿1".to_string(),
            old_time,
            vec![],
            vec!["mock-main".to_string()],
        );

        // 未来の投稿（対象外）
        let future_time = now + Duration::minutes(10);
        let post2 = ScheduledPost::new(
            "テスト投稿2".to_string(),
            future_time,
            vec![],
            vec!["mock-main".to_string()],
        );

        store.create_post(post1.clone()).await.unwrap();
        store.create_post(post2.clone()).await.unwrap();

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> =
            vec![Arc::new(MockSnsClient::success("mock-main"))];

        let executor = ScheduledPostExecutor::new(store.clone(), clients, false);
        executor.execute_pending_posts().await.unwrap();

        // 1は投稿済みになっているはず
        let p1 = store.get_post_by_id(&post1.id).await.unwrap().unwrap();
        assert_eq!(p1.status, "投稿済み");

        // 2はまだ予約済みのままであるはず
        let p2 = store.get_post_by_id(&post2.id).await.unwrap().unwrap();
        assert_eq!(p2.status, "予約済み");
    }

    /// 投稿が失敗した場合はステータスが「失敗」になり、理由が記録される。
    #[tokio::test]
    async fn test_failed_post_is_marked_failed() {
        let (store, _tmp) = temp_store();
        let post = seed_due_post(&store, "失敗する投稿", vec!["mock-main".to_string()]).await;

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![Arc::new(MockSnsClient::new(
            "mock-main",
            MockBehavior::Failure,
        ))];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        let updated = store.get_post_by_id(&post.id).await.unwrap().unwrap();
        assert_eq!(updated.status, "失敗");
        let msg = updated.error_message.expect("失敗理由が記録されるはず");
        assert!(msg.contains("mock-main"), "実際の値: {}", msg);
        assert!(msg.contains("投稿が拒否されました"), "実際の値: {}", msg);
    }

    /// 送信自体がエラーになった場合も「失敗」として記録される。
    #[tokio::test]
    async fn test_errored_post_is_marked_failed() {
        let (store, _tmp) = temp_store();
        let post = seed_due_post(&store, "エラーになる投稿", vec!["mock-main".to_string()]).await;

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![Arc::new(MockSnsClient::new(
            "mock-main",
            MockBehavior::Error,
        ))];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        let updated = store.get_post_by_id(&post.id).await.unwrap().unwrap();
        assert_eq!(updated.status, "失敗");
        assert!(
            updated
                .error_message
                .unwrap()
                .contains("ネットワークエラー")
        );
    }

    /// 対象SNSのクライアントが見つからない場合も「失敗」になる。
    #[tokio::test]
    async fn test_missing_client_is_marked_failed() {
        let (store, _tmp) = temp_store();
        let post = seed_due_post(&store, "宛先不明", vec!["存在しないSNS".to_string()]).await;

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> =
            vec![Arc::new(MockSnsClient::success("mock-main"))];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        let updated = store.get_post_by_id(&post.id).await.unwrap().unwrap();
        assert_eq!(updated.status, "失敗");
        assert!(
            updated
                .error_message
                .unwrap()
                .contains("SnsClient not found")
        );
    }

    /// 一部のSNSだけ失敗した場合も全体としては「失敗」になる。
    #[tokio::test]
    async fn test_partial_failure_marks_whole_post_failed() {
        let (store, _tmp) = temp_store();
        let post = seed_due_post(
            &store,
            "片方だけ失敗",
            vec!["ok-account".to_string(), "ng-account".to_string()],
        )
        .await;

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![
            Arc::new(MockSnsClient::success("ok-account")),
            Arc::new(MockSnsClient::new("ng-account", MockBehavior::Failure)),
        ];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        let updated = store.get_post_by_id(&post.id).await.unwrap().unwrap();
        assert_eq!(updated.status, "失敗");
        let msg = updated.error_message.unwrap();
        assert!(msg.contains("ng-account"), "実際の値: {}", msg);
        assert!(
            !msg.contains("ok-account"),
            "成功した方は記録しない: {}",
            msg
        );
    }

    /// ドライランでは送信せず、予約データも一切変更しない。
    ///
    /// 投稿済みや失敗に変えると、その予約は本番で投稿されなくなる。
    #[tokio::test]
    async fn ドライランは送信せず予約データも変えない() {
        let (store, tmp) = temp_store();
        seed_due_post(&store, "宛先あり", vec!["mock-main".to_string()]).await;
        seed_due_post(&store, "宛先不明", vec!["存在しないSNS".to_string()]).await;

        // 通常の実行なら保持期間切れで削除される完了済みレコード
        let stale = Local::now() - Duration::hours(48);
        let mut done = ScheduledPost::new("古い完了分".to_string(), stale, vec![], vec![]);
        done.status = "投稿済み".to_string();
        done.updated_at = stale;
        store.create_post(done).await.unwrap();

        let before = std::fs::read_to_string(tmp.path()).unwrap();

        let client = Arc::new(MockSnsClient::success("mock-main"));
        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![client.clone()];
        ScheduledPostExecutor::new(store.clone(), clients, true)
            .execute_pending_posts()
            .await
            .unwrap();

        assert!(
            client.received.lock().unwrap().is_empty(),
            "送信してはいけない"
        );
        assert_eq!(std::fs::read_to_string(tmp.path()).unwrap(), before);
    }

    /// media_files のURLは image_url、ローカルパスは media_paths として渡される。
    #[tokio::test]
    async fn test_media_files_are_split_by_kind() {
        let (store, _tmp) = temp_store();
        let mut post = ScheduledPost::new(
            "メディア付き".to_string(),
            Local::now() - Duration::minutes(5),
            vec![
                "https://example.com/a.png".to_string(),
                "data/uploads/b.png".to_string(),
            ],
            vec!["mock-main".to_string()],
        );
        post.link_url = Some("https://example.com/article".to_string());
        store.create_post(post).await.unwrap();

        let client = Arc::new(MockSnsClient::success("mock-main"));
        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![client.clone()];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        let received = client.received.lock().unwrap();
        assert_eq!(received.len(), 1);
        assert_eq!(
            received[0].image_url.as_deref(),
            Some("https://example.com/a.png")
        );
        assert_eq!(
            received[0].media_paths.as_deref(),
            Some(["data/uploads/b.png".to_string()].as_slice())
        );
        assert_eq!(
            received[0].link_url.as_deref(),
            Some("https://example.com/article")
        );
    }

    /// 予約投稿の ai_generated とカスタム注記が PostContent へ伝搬する。
    #[tokio::test]
    async fn ai_generatedと注記がpost_contentに伝搬する() {
        let (store, _tmp) = temp_store();
        let mut post = ScheduledPost::new(
            "AI予約投稿".to_string(),
            Local::now() - Duration::minutes(5),
            vec![],
            vec!["mock-main".to_string()],
        );
        post.ai_generated = true;
        store.create_post(post).await.unwrap();

        let client = Arc::new(MockSnsClient::success("mock-main"));
        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![client.clone()];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .with_ai_generated_note(Some("※ AI予約テスト".to_string()))
            .execute_pending_posts()
            .await
            .unwrap();

        let received = client.received.lock().unwrap();
        assert_eq!(received.len(), 1);
        assert!(received[0].ai_generated);
        assert_eq!(
            received[0].ai_generated_note.as_deref(),
            Some("※ AI予約テスト")
        );
    }

    /// 「投稿済み」の予約は再実行されない。
    #[tokio::test]
    async fn test_already_posted_is_skipped() {
        let (store, _tmp) = temp_store();
        let mut post = ScheduledPost::new(
            "既に投稿済み".to_string(),
            Local::now() - Duration::minutes(5),
            vec![],
            vec!["mock-main".to_string()],
        );
        post.status = "投稿済み".to_string();
        store.create_post(post).await.unwrap();

        let client = Arc::new(MockSnsClient::success("mock-main"));
        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![client.clone()];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        assert!(client.received.lock().unwrap().is_empty());
    }

    // ---- Python 版が残した旧語彙データへの防御（Agy #366）----

    /// 旧語彙 "投稿完了" / "実行済み" のレコードを、未投稿と誤認して再送信しない。
    ///
    /// 正規化を通さずに `status == "予約済み"` で判定していた頃も再送信はされなかったが、
    /// 正規化の導入で挙動が変わっていないことを固定する回帰テスト。
    #[tokio::test]
    async fn 旧語彙の完了済みレコードは再投稿されない() {
        for legacy in ["投稿完了", "実行済み", "スキップ"] {
            let (store, _tmp) = temp_store();
            let mut post = ScheduledPost::new(
                format!("旧語彙: {legacy}"),
                Local::now() - Duration::minutes(5),
                vec![],
                vec!["mock-main".to_string()],
            );
            post.status = legacy.to_string();
            store.create_post(post).await.unwrap();

            let client = Arc::new(MockSnsClient::success("mock-main"));
            let clients: Vec<Arc<dyn SnsClient + Send + Sync>> = vec![client.clone()];
            ScheduledPostExecutor::new(store.clone(), clients, false)
                .execute_pending_posts()
                .await
                .unwrap();

            assert!(
                client.received.lock().unwrap().is_empty(),
                "status={legacy} のレコードが再投稿された"
            );
        }
    }

    /// 旧語彙の完了レコードもクリーンアップ対象になる。
    ///
    /// 修正前は `"投稿済み"` だけを見ていたため、Python 版由来の "投稿完了" / "実行済み" /
    /// "スキップ" が永久に残り続けていた。
    #[tokio::test]
    async fn 旧語彙の完了レコードもクリーンアップされる() {
        let (store, _tmp) = temp_store();
        let stale = Local::now() - Duration::hours(48);

        for legacy in ["投稿済み", "投稿完了", "実行済み", "スキップ"] {
            let mut post = ScheduledPost::new(
                format!("古い: {legacy}"),
                stale,
                vec![],
                vec!["mock-main".to_string()],
            );
            post.status = legacy.to_string();
            post.updated_at = stale;
            store.create_post(post).await.unwrap();
        }

        // 未完了のものは掃除されてはならない
        let mut pending = ScheduledPost::new(
            "未来の予約".to_string(),
            Local::now() + Duration::hours(1),
            vec![],
            vec!["mock-main".to_string()],
        );
        pending.updated_at = stale;
        let pending_id = pending.id.clone();
        store.create_post(pending).await.unwrap();

        let mut failed = ScheduledPost::new(
            "失敗して残すもの".to_string(),
            stale,
            vec![],
            vec!["mock-main".to_string()],
        );
        failed.status = "失敗".to_string();
        failed.updated_at = stale;
        let failed_id = failed.id.clone();
        store.create_post(failed).await.unwrap();

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> =
            vec![Arc::new(MockSnsClient::success("mock-main"))];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .execute_pending_posts()
            .await
            .unwrap();

        let remaining = store.get_all_posts().await.unwrap();
        let remaining_ids: Vec<_> = remaining.iter().map(|p| p.id.clone()).collect();

        assert!(
            remaining_ids.contains(&pending_id),
            "未来の予約が掃除された: {remaining_ids:?}"
        );
        assert!(
            remaining_ids.contains(&failed_id),
            "失敗レコードが掃除された（原因調査できなくなる）: {remaining_ids:?}"
        );
        assert_eq!(
            remaining.len(),
            2,
            "終端ステータスの4件が掃除されていない: {:?}",
            remaining.iter().map(|p| &p.status).collect::<Vec<_>>()
        );
    }

    #[tokio::test]
    async fn カスタム保持期間で古い完了レコードを削除できる() {
        let (store, _tmp) = temp_store();
        let old = Local::now() - Duration::hours(3);

        let mut post = ScheduledPost::new(
            "3時間前に完了".to_string(),
            old,
            vec![],
            vec!["mock-main".to_string()],
        );
        post.status = "投稿済み".to_string();
        post.updated_at = old;
        store.create_post(post).await.unwrap();

        let clients: Vec<Arc<dyn SnsClient + Send + Sync>> =
            vec![Arc::new(MockSnsClient::success("mock-main"))];
        ScheduledPostExecutor::new(store.clone(), clients, false)
            .with_retention_hours(1.0)
            .execute_pending_posts()
            .await
            .unwrap();

        assert!(store.get_all_posts().await.unwrap().is_empty());
    }
}
