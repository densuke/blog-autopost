// 投稿作成フォームと添付メディアの処理

import { buildPostRequest, checkMediaFile, toLocalInputValue } from './core.js';
import { appendLog, renderSnsCheckboxes, showToast } from './ui.js';

const ONE_HOUR_MS = 60 * 60 * 1000;

// 添付中のメディア。1件ごとに自分の表示要素への参照を持つ
let attached = [];

const byId = (id) => document.getElementById(id);

function initTargets(accounts) {
  const container = byId('sns-checkboxes');
  if (accounts === null) {
    const message = document.createElement('p');
    message.classList.add('text-muted');
    message.textContent = '設定の読み込みに失敗しました';
    container.replaceChildren(message);
    return;
  }
  renderSnsCheckboxes(container, accounts, { name: 'sns-target', isChecked: () => true });
}

function initScheduleType() {
  const syncCustomDate = () => {
    const selected = document.querySelector('input[name="schedule-type"]:checked');
    const custom = selected?.value === 'custom';
    byId('custom-date-container').hidden = !custom;
    if (custom && !byId('scheduled-at').value) {
      byId('scheduled-at').value = toLocalInputValue(new Date(Date.now() + ONE_HOUR_MS));
    }
  };
  for (const radio of document.querySelectorAll('input[name="schedule-type"]')) {
    radio.addEventListener('change', syncCustomDate);
  }
  syncCustomDate();
}

function setStatus(media, status, text) {
  media.item.dataset.status = status;
  media.statusText.textContent = text;
}

function createMedia(file) {
  const media = { path: null, url: null };

  media.item = document.createElement('li');
  media.item.classList.add('media-item');
  if (file.type.startsWith('image/')) {
    media.url = URL.createObjectURL(file);
    const thumb = document.createElement('img');
    thumb.classList.add('media-thumb');
    thumb.src = media.url;
    thumb.alt = file.name;
    media.item.append(thumb);
  }

  const name = document.createElement('span');
  name.classList.add('media-name');
  name.textContent = file.name;

  media.statusText = document.createElement('span');
  media.statusText.classList.add('media-status');

  const remove = document.createElement('button');
  remove.type = 'button';
  remove.classList.add('btn', 'btn-danger', 'btn-compact');
  remove.setAttribute('aria-label', `削除、${file.name}`);
  remove.textContent = '削除';
  remove.addEventListener('click', () => {
    removeMedia(media);
    byId('media-select-btn').focus();
  });

  media.item.append(name, media.statusText, remove);
  setStatus(media, 'uploading', '送信中');
  return media;
}

function removeMedia(media) {
  if (media.url) URL.revokeObjectURL(media.url);
  media.item.remove();
  attached = attached.filter((m) => m !== media);
}

async function uploadMedia(file, media) {
  const form = new FormData();
  form.append('files', file);
  try {
    const res = await fetch('/api/upload', { method: 'POST', body: form });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    const path = data.paths?.[0];
    if (data.success !== true || typeof path !== 'string' || path.length === 0) {
      throw new Error(data.error || 'アップロードに失敗しました');
    }
    // 応答を待つ間に削除されていたら何もしない
    if (!attached.includes(media)) return;
    media.path = path;
    setStatus(media, 'success', '添付済み');
  } catch (err) {
    if (!attached.includes(media)) return;
    setStatus(media, 'error', `失敗（投稿には含まれません）: ${err.message}`);
    const message = `${file.name} のアップロードに失敗しました: ${err.message}`;
    showToast(message, 'error');
    appendLog(message, true);
  }
}

function addFiles(files) {
  for (const file of files) {
    const problem = checkMediaFile(file);
    if (problem) {
      showToast(problem, 'warning');
      continue;
    }
    const media = createMedia(file);
    attached = [...attached, media];
    byId('image-preview-container').append(media.item);
    uploadMedia(file, media);
  }
}

function handlePaste(event) {
  // ダイアログを開いている間は背後のフォームに添付しない
  if (document.querySelector('dialog[open]')) return;
  const files = Array.from(event.clipboardData?.items ?? [])
    .filter((item) => item.kind === 'file' && /^(image|video)\//.test(item.type))
    .map((item) => item.getAsFile())
    .filter(Boolean);
  if (files.length === 0) return;
  event.preventDefault();
  appendLog(`クリップボードから ${files.length} 件のファイルを貼り付けました`);
  addFiles(files);
}

function initMedia() {
  const zone = byId('drop-zone');
  const input = byId('media-upload');

  // 内側の選択ボタンのクリックもここへ伝わる
  zone.addEventListener('click', () => input.click());
  zone.addEventListener('dragover', (event) => {
    event.preventDefault();
    zone.classList.add('is-dragover');
  });
  zone.addEventListener('dragleave', () => zone.classList.remove('is-dragover'));
  zone.addEventListener('drop', (event) => {
    event.preventDefault();
    zone.classList.remove('is-dragover');
    addFiles(event.dataTransfer.files);
  });
  input.addEventListener('change', (event) => {
    addFiles(event.target.files);
    // 同じファイルを選び直せるようにする
    event.target.value = '';
  });
  document.addEventListener('paste', handlePaste);
}

function readForm() {
  const checked = document.querySelectorAll('input[name="sns-target"]:checked');
  return {
    text: byId('post-text').value,
    linkUrl: byId('link-url').value,
    targets: Array.from(checked, (el) => el.value),
    scheduleType: document.querySelector('input[name="schedule-type"]:checked').value,
    scheduledAtLocal: byId('scheduled-at').value,
    mediaPaths: attached.filter((m) => m.path).map((m) => m.path),
    sensitive: byId('sensitive-flag').checked,
    aiGenerated: byId('ai-generated-flag').checked,
  };
}

function focusField(field) {
  const element = {
    text: () => byId('post-text'),
    targets: () => document.querySelector('input[name="sns-target"]'),
    scheduledAt: () => byId('scheduled-at'),
  }[field]?.();
  element?.focus();
}

function clearForm() {
  byId('post-text').value = '';
  byId('link-url').value = '';
  byId('sensitive-flag').checked = false;
  byId('ai-generated-flag').checked = false;
  for (const media of attached) removeMedia(media);
}

function logStart(body) {
  const targets = body.targets.join(', ');
  if (body.schedule_type === 'now') {
    appendLog(`${targets} へ投稿しています...`);
    return;
  }
  const when = body.schedule_type === 'next'
    ? '次の投稿枠'
    : new Date(body.scheduled_at).toLocaleString('ja-JP');
  appendLog(`${targets} への投稿を予約しています（${when}）...`);
}

function reportFailure(results) {
  showToast('一部の投稿先で失敗しました', 'error');
  appendLog('失敗した投稿先があります。詳細:', true);
  (results ?? []).forEach((r, i) => {
    if (!r.success) appendLog(`投稿先 ${i + 1} 件目: ${r.error_message}`, true);
  });
}

async function send(body, onScheduled) {
  logStart(body);
  const res = await fetch('/api/post', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  });
  if (!res.ok) throw new Error(`サーバーがエラーを返しました（HTTP ${res.status}）`);
  const data = await res.json();
  // 失敗時は入力と添付を残して再送できるようにする
  if (!data.success) {
    reportFailure(data.results);
    return;
  }
  const now = body.schedule_type === 'now';
  clearForm();
  showToast(now ? '投稿しました' : '予約しました', 'success');
  appendLog(now ? 'すべての投稿先に投稿しました' : 'すべての投稿先の予約を登録しました');
  onScheduled();
}

async function submitPost(button, onScheduled) {
  const request = buildPostRequest(readForm());
  if (!request.ok) {
    showToast(request.message, 'warning');
    focusField(request.field);
    return;
  }
  if (attached.some((m) => m.item.dataset.status === 'uploading')) {
    showToast('メディアのアップロードが終わるまでお待ちください', 'warning');
    return;
  }

  button.disabled = true;
  button.textContent = '送信中...';
  try {
    await send(request.body, onScheduled);
  } catch (err) {
    showToast('通信に失敗しました', 'error');
    appendLog(`通信に失敗しました: ${err.message}`, true);
  } finally {
    button.disabled = false;
    button.textContent = '投稿する';
    // 無効化でフォーカスが外れた場合は戻す
    if (document.activeElement === document.body) button.focus();
  }
}

/**
 * 投稿フォームを結線する。
 * accounts が null のときは設定の取得に失敗したことを表す。
 */
export function initCompose({ accounts, aiNote, onScheduled }) {
  initTargets(accounts);
  if (aiNote) {
    byId('ai-generated-hint').textContent =
      `有効にすると文末に「${aiNote}」を付与し、対応SNS（Threads・X）ではAI生成フラグも有効にします。`;
  }
  initScheduleType();
  initMedia();
  const button = byId('post-btn');
  button.addEventListener('click', () => submitPost(button, onScheduled));
}
