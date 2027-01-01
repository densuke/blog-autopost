// 予約編集ダイアログの表示と更新送信を担う

import {
  buildUpdateRequest,
  schedulePath,
  statusOptions,
  toLocalInputValue,
} from './core.js';
import { appendLog, renderSnsCheckboxes, showToast } from './ui.js';

let current = null;

/** 編集ダイアログの保存・キャンセルボタンと終了時フォーカス復帰を結線する */
export function initEdit() {
  const dialog = document.getElementById('edit-modal');
  document.getElementById('edit-cancel-btn').addEventListener('click', () => {
    dialog.close();
  });
  document.getElementById('edit-save-btn').addEventListener('click', saveEdit);
  dialog.addEventListener('close', () => {
    // 前の非同期 close 発火前に別予約を開き直していたら新しい current を消さない
    if (dialog.open) return;
    const closed = current;
    if (!closed) return;
    current = null;
    const lost = !closed.trigger?.isConnected || closed.trigger.disabled
      || document.activeElement === document.body || document.activeElement?.disabled;
    if (lost) closed.onClosed?.(closed.post.id);
  });
}

/** 編集ダイアログに予約内容を展開して開く */
export function openEdit(post, { accounts, onSaved, runExclusive, onClosed }) {
  current = { post, accounts, onSaved, runExclusive, onClosed, trigger: document.activeElement };
  const error = document.getElementById('edit-error');
  error.textContent = '';
  error.hidden = true;
  document.getElementById('edit-post-text').value = post.content ?? '';
  document.getElementById('edit-scheduled-at').value = toLocalInputValue(post.scheduled_at);
  document.getElementById('edit-link-url').value = post.link_url || '';
  document.getElementById('edit-ai-generated-flag').checked = Boolean(post.ai_generated);

  const status = document.getElementById('edit-status');
  const options = statusOptions(post.status);
  status.replaceChildren(...options.map((opt) => {
    const option = document.createElement('option');
    option.value = opt.value;
    option.textContent = opt.label;
    return option;
  }));
  status.value = options.some((opt) => opt.value === post.status)
    ? post.status
    : options[0].value;

  renderSnsCheckboxes(
    document.getElementById('edit-sns-checkboxes'),
    accounts,
    {
      name: 'edit-sns-target',
      isChecked: (account) => Array.isArray(post.target_sns)
        && post.target_sns.includes(account.name),
    },
  );
  document.getElementById('edit-save-btn').disabled = false;
  document.getElementById('edit-modal').showModal();
}

function readEditInput(post) {
  const targets = [...document.querySelectorAll('input[name="edit-sns-target"]:checked')]
    .map((input) => input.value);
  return {
    text: document.getElementById('edit-post-text').value,
    scheduledAtLocal: document.getElementById('edit-scheduled-at').value,
    targets,
    status: document.getElementById('edit-status').value,
    mediaFiles: post.media_files,
    linkUrl: document.getElementById('edit-link-url').value,
    aiGenerated: document.getElementById('edit-ai-generated-flag').checked,
  };
}

function showEditError(message) {
  const error = document.getElementById('edit-error');
  error.textContent = message;
  error.hidden = false;
}

async function putEdit(editing, body) {
  const saveButton = document.getElementById('edit-save-btn');
  saveButton.disabled = true;
  try {
    const res = await fetch(schedulePath(editing.post.id), {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(body),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    appendLog(`予約 ${editing.post.id} を更新しました`);
    if (current === editing) {
      current = null;
      document.getElementById('edit-modal').close();
    }
    showToast('予約を更新しました', 'success');
    await editing.onSaved();
  } catch (err) {
    const message = err?.message ?? String(err);
    appendLog(`予約 ${editing.post.id} の更新に失敗しました: ${message}`, true);
    if (current === editing) showEditError(`予約の更新に失敗しました: ${message}`);
  } finally {
    if (current === editing) {
      saveButton.disabled = false;
      const dialog = document.getElementById('edit-modal');
      if (dialog.open && (document.activeElement === document.body || document.activeElement === dialog)) {
        saveButton.focus();
      }
    }
  }
}

async function saveEdit() {
  if (!current) return;
  const editing = current;
  const result = buildUpdateRequest(readEditInput(editing.post));
  if (!result.ok) {
    showEditError(result.message);
    const fields = {
      text: '#edit-post-text',
      scheduledAt: '#edit-scheduled-at',
      targets: 'input[name="edit-sns-target"]',
      status: '#edit-status',
    };
    document.querySelector(fields[result.field])?.focus();
    return;
  }
  const run = editing.runExclusive;
  if (!run) {
    await putEdit(editing, result.body);
    return;
  }
  const acquired = await run(() => putEdit(editing, result.body));
  if (!acquired && current === editing) showEditError('前の操作が終わるまでお待ちください');
}
