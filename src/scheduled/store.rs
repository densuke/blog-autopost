use crate::scheduled::models::ScheduledPost;
use anyhow::{Context, Result};
use chrono::{DateTime, Duration, Local};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::sync::Mutex;

/// 一時ファイル名に使う連番。同一プロセス内の多重書き出しでも衝突させない。
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

pub struct JsonScheduledPostStore {
    file_path: PathBuf,
    lock: Mutex<()>,
}

impl JsonScheduledPostStore {
    pub fn new<P: Into<PathBuf>>(file_path: P) -> Self {
        Self {
            file_path: file_path.into(),
            lock: Mutex::new(()),
        }
    }

    /// プロセス間ロック専用ファイルのパスを返す。
    ///
    /// データ本体を直接 `truncate(true)` で開くとロック取得前に内容を消して
    /// しまうため、専用ファイル上で排他制御し、本体は一時ファイルから rename で
    /// 原子的に差し替える。
    fn lock_path(&self) -> PathBuf {
        let mut name = self
            .file_path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| std::ffi::OsString::from("scheduled_posts.json"));
        name.push(".lock");
        match self.file_path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
            _ => PathBuf::from(name),
        }
    }

    /// 原子的な置き換えに使う一時ファイルのパスを返す。
    fn tmp_path(&self) -> PathBuf {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let mut name = self
            .file_path
            .file_name()
            .map(|n| n.to_os_string())
            .unwrap_or_else(|| std::ffi::OsString::from("scheduled_posts.json"));
        name.push(format!(".tmp.{}.{}", std::process::id(), seq));
        match self.file_path.parent() {
            Some(parent) if !parent.as_os_str().is_empty() => parent.join(name),
            _ => PathBuf::from(name),
        }
    }

    fn open_lock_file(&self) -> Result<std::fs::File> {
        if let Some(parent) = self.file_path.parent()
            && !parent.as_os_str().is_empty()
        {
            std::fs::create_dir_all(parent).ok();
        }
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(self.lock_path())
            .context("Failed to open scheduled posts lock file")
    }

    // 内部用ヘルパー：ファイルを読み込む（ロックファイル上でプロセス間共有ロック）
    fn read_all_unlocked(&self) -> Result<Vec<ScheduledPost>> {
        if !self.file_path.exists() {
            return Ok(Vec::new());
        }
        let lock_file = self.open_lock_file()?;
        let lock = fd_lock::RwLock::new(lock_file);
        let _read_guard = lock
            .read()
            .context("Failed to acquire read lock on scheduled posts file")?;

        if !self.file_path.exists() {
            return Ok(Vec::new());
        }
        let content = std::fs::read_to_string(&self.file_path)
            .context("Failed to read scheduled posts file content")?;

        if content.trim().is_empty() {
            return Ok(Vec::new());
        }
        let posts: Vec<ScheduledPost> =
            serde_json::from_str(&content).context("Failed to parse scheduled posts JSON")?;
        Ok(posts)
    }

    // 内部用ヘルパー：ファイルに書き込む（ロックファイル上で排他ロック＋原子的リネーム）
    fn write_all_unlocked(&self, posts: &[ScheduledPost]) -> Result<()> {
        let lock_file = self.open_lock_file()?;
        let mut lock = fd_lock::RwLock::new(lock_file);
        let _write_guard = lock
            .write()
            .context("Failed to acquire write lock on scheduled posts file")?;

        let content = serde_json::to_string_pretty(posts)
            .context("Failed to serialize scheduled posts to JSON")?;

        let tmp_path = self.tmp_path();
        {
            use std::io::Write;
            let mut tmp = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .open(&tmp_path)
                .context("Failed to open temporary scheduled posts file for writing")?;
            if let Err(e) = tmp
                .write_all(content.as_bytes())
                .and_then(|_| tmp.flush())
                .and_then(|_| tmp.sync_all())
            {
                drop(tmp);
                std::fs::remove_file(&tmp_path).ok();
                return Err(e).context("Failed to write temporary scheduled posts file");
            }
        }
        if let Err(e) = std::fs::rename(&tmp_path, &self.file_path) {
            std::fs::remove_file(&tmp_path).ok();
            return Err(e).context("Failed to replace scheduled posts file");
        }
        Ok(())
    }

    pub async fn get_all_posts(&self) -> Result<Vec<ScheduledPost>> {
        let _guard = self.lock.lock().await;
        self.read_all_unlocked()
    }

    #[allow(dead_code)]
    pub async fn get_post_by_id(&self, id: &str) -> Result<Option<ScheduledPost>> {
        let _guard = self.lock.lock().await;
        let posts = self.read_all_unlocked()?;
        Ok(posts.into_iter().find(|p| p.id == id))
    }

    pub async fn create_post(&self, post: ScheduledPost) -> Result<ScheduledPost> {
        let _guard = self.lock.lock().await;
        let mut posts = self.read_all_unlocked()?;
        posts.push(post.clone());
        self.write_all_unlocked(&posts)?;
        Ok(post)
    }

    pub async fn update_post(
        &self,
        id: &str,
        updated: ScheduledPost,
    ) -> Result<Option<ScheduledPost>> {
        let _guard = self.lock.lock().await;
        let mut posts = self.read_all_unlocked()?;
        if let Some(pos) = posts.iter().position(|p| p.id == id) {
            posts[pos] = updated.clone();
            self.write_all_unlocked(&posts)?;
            Ok(Some(updated))
        } else {
            Ok(None)
        }
    }

    #[allow(dead_code)]
    pub async fn delete_post(&self, id: &str) -> Result<bool> {
        let _guard = self.lock.lock().await;
        let mut posts = self.read_all_unlocked()?;
        let orig_len = posts.len();
        posts.retain(|p| p.id != id);
        if posts.len() != orig_len {
            self.write_all_unlocked(&posts)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub async fn get_posts_by_sns_and_time(
        &self,
        sns_name: &str,
        time: DateTime<Local>,
        tolerance_minutes: i64,
    ) -> Result<Vec<ScheduledPost>> {
        let _guard = self.lock.lock().await;
        let posts = self.read_all_unlocked()?;

        let start_time = time - Duration::minutes(tolerance_minutes);
        let end_time = time + Duration::minutes(tolerance_minutes);

        let filtered = posts
            .into_iter()
            .filter(|p| {
                p.target_sns.contains(&sns_name.to_string())
                    && p.scheduled_at >= start_time
                    && p.scheduled_at <= end_time
                    && p.status != "失敗"
            })
            .collect();
        Ok(filtered)
    }

    pub async fn delete_posts_older_than(
        &self,
        cutoff: DateTime<Local>,
        statuses: Option<Vec<String>>,
    ) -> Result<usize> {
        let _guard = self.lock.lock().await;
        let mut posts = self.read_all_unlocked()?;
        let orig_len = posts.len();

        posts.retain(|p| {
            let status_match = match &statuses {
                Some(s) => s.contains(&p.status),
                None => true,
            };
            if !status_match {
                return true;
            }

            let ref_time = p.updated_at;
            ref_time > cutoff
        });

        let deleted_count = orig_len - posts.len();
        if deleted_count > 0 {
            self.write_all_unlocked(&posts)?;
        }
        Ok(deleted_count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::NamedTempFile;

    #[tokio::test]
    async fn test_store_operations() {
        let temp_file = NamedTempFile::new().unwrap();
        let store = JsonScheduledPostStore::new(temp_file.path());

        // 1. 最初は空であること
        let posts = store.get_all_posts().await.unwrap();
        assert!(posts.is_empty());

        // 2. 作成
        let time = Local::now();
        let post = ScheduledPost::new(
            "テスト投稿".to_string(),
            time,
            vec![],
            vec!["x-main".to_string()],
        );
        let created = store.create_post(post.clone()).await.unwrap();
        assert_eq!(created.content, "テスト投稿");

        // 3. 取得
        let fetched = store.get_post_by_id(&created.id).await.unwrap().unwrap();
        assert_eq!(fetched.content, "テスト投稿");

        // 4. 更新
        let mut to_update = fetched.clone();
        to_update.content = "更新された投稿".to_string();
        let updated = store
            .update_post(&created.id, to_update)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(updated.content, "更新された投稿");

        // 5. SNSと時間による取得
        let by_time = store
            .get_posts_by_sns_and_time("x-main", time, 5)
            .await
            .unwrap();
        assert_eq!(by_time.len(), 1);
        assert_eq!(by_time[0].content, "更新された投稿");

        // 別SNSでは取得できないこと
        let by_time_other = store
            .get_posts_by_sns_and_time("bluesky-main", time, 5)
            .await
            .unwrap();
        assert!(by_time_other.is_empty());

        // 時間外では取得できないこと
        let by_time_out = store
            .get_posts_by_sns_and_time("x-main", time + Duration::minutes(10), 5)
            .await
            .unwrap();
        assert!(by_time_out.is_empty());

        // 6. 削除
        let deleted = store.delete_post(&created.id).await.unwrap();
        assert!(deleted);

        let posts_after = store.get_all_posts().await.unwrap();
        assert!(posts_after.is_empty());

        // 7. 古い投稿の一括削除テスト
        // テスト用の投稿をいくつか作成
        let now = Local::now();
        let old_time = now - Duration::days(5);

        let mut post_old = ScheduledPost::new(
            "古い投稿".to_string(),
            old_time,
            vec![],
            vec!["x-main".to_string()],
        );
        post_old.status = "投稿済み".to_string();
        post_old.updated_at = old_time;

        let mut post_new = ScheduledPost::new(
            "新しい投稿".to_string(),
            now,
            vec![],
            vec!["x-main".to_string()],
        );
        post_new.status = "投稿済み".to_string();
        post_new.updated_at = now;

        store.create_post(post_old).await.unwrap();
        store.create_post(post_new).await.unwrap();

        // 3日前を閾値にして削除
        let cutoff = now - Duration::days(3);
        let deleted_count = store
            .delete_posts_older_than(cutoff, Some(vec!["投稿済み".to_string()]))
            .await
            .unwrap();
        assert_eq!(deleted_count, 1);

        let remaining = store.get_all_posts().await.unwrap();
        assert_eq!(remaining.len(), 1);
        assert_eq!(remaining[0].content, "新しい投稿");
    }

    #[tokio::test]
    async fn test_atomic_write_leaves_no_tmp_and_no_trailing_garbage() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("scheduled_posts.json");
        let store = JsonScheduledPostStore::new(&path);

        let p1 = ScheduledPost::new(
            "非常に長い本文".repeat(100),
            Local::now(),
            vec![],
            vec!["x-main".to_string()],
        );
        store.create_post(p1.clone()).await.unwrap();

        let mut short = p1.clone();
        short.content = "短".to_string();
        store.update_post(&p1.id, short).await.unwrap();

        let loaded = store.get_all_posts().await.unwrap();
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].content, "短");

        // 一時ファイルが残っていないこと
        let entries: Vec<_> = std::fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        assert!(
            entries.iter().all(|n| !n.contains(".tmp.")),
            "一時ファイルが残っている: {:?}",
            entries
        );
    }
}
