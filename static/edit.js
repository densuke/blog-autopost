import {
  buildUpdateRequest,
  schedulePath,
  statusOptions,
  toLocalInputValue,
} from './core.js';
import { appendLog, renderSnsCheckboxes, showToast } from './ui.js';

let current = null;

export function initEdit() {
  document.getElementById('edit-cancel-btn').addEventListener('click', () => {
    document.getElementById('edit-modal').close();
  });
  document.getElementById('edit-save-btn').addEventListener('click', saveEdit);
}

export function openEdit(post, { accounts, onSaved }) {
  current = { post, accounts, onSaved };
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
    : options[0]?.value ?? '';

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

async function saveEdit() {
  if (!current) return;
  const editing = current;
  const saveButton = document.getElementById('edit-save-btn');
  const error = document.getElementById('edit-error');
  const targets = [...document.querySelectorAll('input[name="edit-sns-target"]:checked')]
    .map((input) => input.value);
  const result = buildUpdateRequest({
    text: document.getElementById('edit-post-text').value,
    scheduledAtLocal: document.getElementById('edit-scheduled-at').value,
    targets,
    status: document.getElementById('edit-status').value,
    mediaFiles: editing.post.media_files,
    linkUrl: document.getElementById('edit-link-url').value,
    aiGenerated: document.getElementById('edit-ai-generated-flag').checked,
  });
  if (!result.ok) {
    error.textContent = result.message;
    error.hidden = false;
    const fields = {
      text: '#edit-post-text',
      scheduledAt: '#edit-scheduled-at',
      targets: 'input[name="edit-sns-target"]',
      status: '#edit-status',
    };
    document.querySelector(fields[result.field])?.focus();
    return;
  }

  saveButton.disabled = true;
  try {
    const res = await fetch(schedulePath(editing.post.id), {
      method: 'PUT',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify(result.body),
    });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    appendLog(`予約 ${editing.post.id} を更新しました`);
    if (current === editing) {
      document.getElementById('edit-modal').close();
      current = null;
    }
    showToast('予約を更新しました', 'success');
    editing.onSaved();
  } catch (err) {
    const message = err?.message ?? String(err);
    appendLog(`予約 ${editing.post.id} の更新に失敗しました: ${message}`, true);
    if (current === editing) {
      error.textContent = `予約の更新に失敗しました: ${message}`;
      error.hidden = false;
    }
  } finally {
    if (current === editing) saveButton.disabled = false;
  }
}
