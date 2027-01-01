// Web UI の判定と組み立てを担う純粋関数群

const POSTED_STATUSES = ['投稿済み', '投稿完了', '実行済み'];
const BASE_STATUSES = ['予約済み', '投稿済み', '失敗'];
const MEDIA_TYPES = [
  'image/jpeg',
  'image/png',
  'image/gif',
  'image/webp',
  'video/mp4',
  'video/quicktime',
];
const MAX_MEDIA_BYTES = 10 * 1024 * 1024;

/** 投稿済みか（旧語彙を含む） */
export function isPostedStatus(status) {
  return POSTED_STATUSES.includes(status);
}

/** 表示上の状態の種類を返す */
export function statusKind(status) {
  if (isPostedStatus(status)) return 'posted';
  if (status === '予約済み') return 'pending';
  if (status === '失敗') return 'failed';
  return 'other';
}

/** 状態の選択肢を返す。基本外の現在値は保存で失われないよう先頭に残す */
export function statusOptions(current) {
  const base = BASE_STATUSES.map((s) => ({ value: s, label: s }));
  if (typeof current !== 'string' || current === '') {
    return [{ value: '', label: '状態を選択してください' }, ...base];
  }
  if (BASE_STATUSES.includes(current)) return base;
  return [{ value: current, label: `${current}（現在の値）` }, ...base];
}

/**
 * エラー本文を人が読める長さに要約する。
 * 投稿先が 5xx のとき HTML ページが丸ごと入ることがあるため、主要な文言だけ拾う。
 */
export function summarizeError(msg, limit = 200) {
  if (!msg) return '送信に失敗しました';
  let s = String(msg);
  if (/<\s*(!doctype|html|body)\b/i.test(s)) {
    const title = s.match(/<title[^>]*>([\s\S]*?)<\/title>/i);
    const h1 = s.match(/<h1[^>]*>([\s\S]*?)<\/h1>/i);
    const picked = (h1 && h1[1]) || (title && title[1]) || s.replace(/<[^>]*>/g, ' ');
    // 送信先の名前など、HTML より前に付く接頭辞は残す
    const prefix = s.split(/<\s*(?:!doctype|html)/i)[0].trim();
    s = (prefix ? prefix + ' ' : '') + picked;
  }
  s = s.replace(/\s+/g, ' ').trim();
  return s.length > limit ? s.slice(0, limit) + '…' : s;
}

/** 設定応答から SNS アカウント一覧を得る。旧形式は active_sns のみ持つ */
export function resolveSnsAccounts(config) {
  if (Array.isArray(config?.sns_accounts) && config.sns_accounts.length > 0) {
    return config.sns_accounts;
  }
  return (config?.active_sns ?? []).map((label) => ({
    // 貪欲一致。アカウント名自体が括弧を含む場合に対応する
    name: label.match(/\((.+)\)$/)?.[1] || label,
    sns_type: '',
    label,
  }));
}

function parseDate(value) {
  if (!(value instanceof Date) && !(typeof value === 'string' && value)) return null;
  const date = new Date(value);
  return Number.isNaN(date.getTime()) ? null : date;
}

/** datetime-local 入力欄向けのローカル時刻表記にする。不正なら空文字 */
export function toLocalInputValue(value) {
  const date = parseDate(value);
  if (!date) return '';
  const pad = (n) => String(n).padStart(2, '0');
  const day = `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}`;
  return `${day}T${pad(date.getHours())}:${pad(date.getMinutes())}`;
}

const invalid = (field, message) => ({ ok: false, field, message });
const invalidText = () => invalid('text', '本文を入力してください');
const invalidTargets = () => invalid('targets', '投稿先を1つ以上選択してください');
const invalidDate = () => invalid('scheduledAt', '予約日時を指定してください');

/** 投稿 API の本文を検証して組み立てる */
export function buildPostRequest(input) {
  const text = input.text.trim();
  if (!text) return invalidText();
  if (input.targets.length === 0) return invalidTargets();
  const custom = input.scheduleType === 'custom';
  const date = custom ? parseDate(input.scheduledAtLocal) : null;
  if (custom && !date) return invalidDate();
  return {
    ok: true,
    body: {
      text,
      image_url: null,
      media_paths: input.mediaPaths.length > 0 ? input.mediaPaths : null,
      link_url: input.linkUrl.trim() || null,
      targets: input.targets,
      schedule_type: input.scheduleType,
      scheduled_at: date ? date.toISOString() : null,
      sensitive: input.sensitive,
      ai_generated: input.aiGenerated,
    },
  };
}

/** 予約更新 API の本文を検証して組み立てる */
export function buildUpdateRequest(input) {
  const text = input.text.trim();
  if (!text) return invalidText();
  const date = parseDate(input.scheduledAtLocal);
  if (!date) return invalidDate();
  if (input.targets.length === 0) return invalidTargets();
  if (!input.status) return invalid('status', '状態を選択してください');
  return {
    ok: true,
    body: {
      content: text,
      scheduled_at: date.toISOString(),
      target_sns: input.targets,
      status: input.status,
      media_files: input.mediaFiles ?? null,
      link_url: input.linkUrl.trim() || null,
      ai_generated: input.aiGenerated,
    },
  };
}

/** 添付できないファイルなら理由を、問題なければ null を返す */
export function checkMediaFile(file) {
  if (!MEDIA_TYPES.includes(file.type)) return `対応していないファイル形式です: ${file.name}`;
  if (file.size > MAX_MEDIA_BYTES) return `ファイルが大きすぎます（最大10MB）: ${file.name}`;
  return null;
}

/** 予約1件の API パス。パスが別の階層を指す ID は拒否する */
export function schedulePath(id) {
  if (typeof id !== 'string' || ['', '.', '..'].includes(id)) {
    throw new Error('不正な予約IDです');
  }
  return `/api/schedules/${encodeURIComponent(id)}`;
}

function isTypingTarget(target) {
  if (!target) return false;
  if (target.isContentEditable) return true;
  if (target.tagName === 'INPUT') return !['checkbox', 'radio'].includes(target.type);
  return target.tagName === 'TEXTAREA' || target.tagName === 'SELECT';
}

/** キー操作でヘルプを開いてよいか。入力中や日本語変換中は開かない */
export function shouldOpenHelp(event, ctx) {
  if (event.key !== '?' || event.ctrlKey || event.metaKey || event.altKey) return false;
  if (event.repeat || event.isComposing || event.defaultPrevented || event.keyCode === 229) {
    return false;
  }
  return ctx.enabled && !ctx.dialogOpen && !isTypingTarget(event.target);
}

/** 選択中の予約に対する一括操作の可否と案内文 */
export function bulkActionState(selectedPosts) {
  const selectedCount = selectedPosts.length;
  const failedSelectedCount = selectedPosts.filter((p) => p.status === '失敗').length;
  let hintText = '予約を選択すると一括操作できます';
  if (failedSelectedCount > 0) {
    hintText = `${selectedCount} 件を選択中。うち ${failedSelectedCount} 件を再試行できます`;
  } else if (selectedCount > 0) {
    hintText = `${selectedCount} 件を選択中。再試行できる失敗予約はありません`;
  }
  return {
    selectedCount,
    failedSelectedCount,
    canRequeue: failedSelectedCount > 0,
    canDelete: selectedCount > 0,
    hintText,
  };
}
