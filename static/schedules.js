// 予約一覧の表示と、行操作・一括操作を担う

import { bulkActionState, isPostedStatus, schedulePath, statusKind, summarizeError } from './core.js';
import { appendLog, showToast } from './ui.js';
import { initEdit, openEdit } from './edit.js';

const LOAD_ERROR = '予約一覧の読み込みに失敗しました';
const BUSY_MESSAGE = '前の操作が終わるまでお待ちください';
const CONTENT_LIMIT = 50;

let currentAccounts = [];
let posts = [];
let requestSeq = 0;
// 全操作で共有する。「今すぐ投稿」の連打などによる二重実行を防ぐ
let busy = false;

const byId = (id) => document.getElementById(id);

function el(tag, className, text) {
  const node = document.createElement(tag);
  if (className) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function badge(text, kind = 'other') {
  const node = el('span', 'badge', text);
  node.dataset.kind = kind;
  return node;
}

function formatDate(value) {
  return new Date(value).toLocaleString('ja-JP', {
    year: 'numeric', month: '2-digit', day: '2-digit', hour: '2-digit', minute: '2-digit',
  });
}

function statusLabel(status) {
  if (statusKind(status) === 'posted') return '投稿済み';
  return status || '状態不明';
}

function buildHead(post, idx) {
  const dtStr = formatDate(post.scheduled_at);
  const targetsLabel = (post.target_sns ?? []).join('・');

  const checkbox = el('input', 'row-select');
  checkbox.type = 'checkbox';
  checkbox.setAttribute('aria-label', `${dtStr}、${targetsLabel}、${idx + 1}件目の予約を選択`);
  const label = el('label', 'tap');
  label.append(checkbox);

  const time = el('time', '', dtStr);
  time.setAttribute('datetime', post.scheduled_at);
  const when = el('h3');
  when.id = `sched-when-${idx}`;
  when.append(time);

  const head = el('div', 'schedule-item-head');
  head.append(label, when, badge(statusLabel(post.status), statusKind(post.status)));
  if (post.ai_generated) head.append(badge('AI生成'));
  return head;
}

function buildActions(post, idx) {
  const actions = el('div', 'schedule-actions');
  const add = (action, className, text) => {
    const button = el('button', `btn btn-compact ${className}`, text);
    button.type = 'button';
    button.dataset.action = action;
    button.setAttribute('aria-describedby', `sched-when-${idx}`);
    actions.append(button);
  };
  if (post.status === '失敗') add('requeue', 'btn-secondary', '再試行');
  if (!isPostedStatus(post.status)) add('post-now', 'btn-secondary', '今すぐ投稿');
  add('edit', 'btn-tertiary', '編集');
  add('delete', 'btn-danger push-end', '削除');
  return actions;
}

function buildItem(post, idx) {
  const item = el('li', 'schedule-item');
  item.dataset.id = post.id;

  const full = post.content ?? '';
  const short = full.length > CONTENT_LIMIT ? `${full.slice(0, CONTENT_LIMIT)}...` : full;
  const content = el('p', 'schedule-content', short);
  content.title = full;

  const targets = el('p', 'schedule-targets', '投稿先: ');
  targets.append(...(post.target_sns ?? []).map((name) => badge(name)));

  item.append(buildHead(post, idx), content, targets);
  if (post.status === '失敗') {
    item.append(el('p', 'schedule-error', `エラー: ${summarizeError(post.error_message)}`));
  }
  item.append(buildActions(post, idx));
  return item;
}

function findRow(id) {
  return Array.from(byId('schedules-list').children).find((li) => li.dataset.id === id);
}

function selectedPosts() {
  const ids = new Set(Array.from(byId('schedules-list').children)
    .filter((li) => li.querySelector('.row-select').checked)
    .map((li) => li.dataset.id));
  return posts.filter((post) => ids.has(post.id));
}

function updateSelection() {
  const selected = selectedPosts();
  const state = bulkActionState(selected);
  byId('bulk-requeue-btn').disabled = !state.canRequeue;
  byId('bulk-delete-btn').disabled = !state.canDelete;
  byId('bulk-hint').textContent = state.hintText;

  const selectAll = byId('select-all');
  selectAll.disabled = posts.length === 0;
  selectAll.checked = posts.length > 0 && selected.length === posts.length;
  selectAll.indeterminate = selected.length > 0 && selected.length < posts.length;
}

function toggleSelectAll() {
  const { checked } = byId('select-all');
  for (const li of byId('schedules-list').children) {
    li.querySelector('.row-select').checked = checked;
  }
  updateSelection();
}

function captureFocus() {
  const active = document.activeElement;
  if (!active || !byId('schedules-list').contains(active)) return null;
  const item = active.closest('li.schedule-item');
  if (!item) return null;
  return { id: item.dataset.id, action: active.dataset.action ?? 'select' };
}

function rowControl(id, action) {
  const selector = action === 'select' ? '.row-select' : `[data-action="${action}"]`;
  return findRow(id)?.querySelector(selector);
}

// 差し替えでフォーカスが失われたときだけ戻す。利用者が移した先は奪わない
function applyFocus(captured, { restoreFocus, neighborIds }) {
  if (!captured && !restoreFocus) return;
  if (document.querySelector('dialog[open]')) return;
  const active = document.activeElement;
  if (active !== document.body && !active?.disabled) return;

  const target = (captured && (rowControl(captured.id, captured.action) ?? rowControl(captured.id, 'edit')))
    || neighborIds.map((id) => rowControl(id, 'select')).find(Boolean)
    || byId('schedules-heading');
  target.focus();
}

function restoreEditFocus(id) {
  if (document.querySelector('dialog[open]')) return;
  const active = document.activeElement;
  if (active === document.body || active?.disabled) (rowControl(id, 'edit') ?? byId('schedules-heading')).focus();
}

function showMessage(text) {
  const message = byId('schedules-message');
  message.textContent = text;
  message.hidden = text === '';
}

function renderPosts(sorted, focusOptions = {}) {
  const { restoreFocus = false, neighborIds = [] } = focusOptions;
  const fragment = document.createDocumentFragment();
  sorted.forEach((post, idx) => fragment.append(buildItem(post, idx)));
  const captured = captureFocus();
  byId('schedules-list').replaceChildren(fragment);
  posts = sorted;
  updateSelection();
  showMessage(sorted.length === 0 ? '予約はありません' : '');
  applyFocus(captured, { restoreFocus, neighborIds });
}

/** 予約一覧を取得して描画し直す。失敗しても例外は投げず、既存の行を残す */
export async function loadSchedules(options = {}) {
  const seq = ++requestSeq;
  try {
    const res = await fetch('/api/schedules');
    if (seq !== requestSeq) return;
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const data = await res.json();
    if (seq !== requestSeq) return;

    const sorted = [...data].sort((a, b) => new Date(a.scheduled_at) - new Date(b.scheduled_at));
    renderPosts(sorted, options);
  } catch (err) {
    if (seq !== requestSeq) return;
    appendLog(`${LOAD_ERROR}: ${err.message}`, true);
    showMessage(LOAD_ERROR);
    showToast(LOAD_ERROR, 'error');
  }
}

// busy 中なら false を返し、実行できたら完了後に解除して true を返す
async function runWithBusy(task) {
  if (busy) return false;
  busy = true;
  try {
    await task();
    return true;
  } finally {
    busy = false;
  }
}

// 確認ダイアログを含む1操作を排他で実行する
async function runExclusive(confirmText, task) {
  if (busy) {
    showToast(BUSY_MESSAGE, 'warning');
    return;
  }
  if (!window.confirm(confirmText)) return;
  await runWithBusy(task);
}

function requeue(id) {
  return runExclusive('この予約を次のタイミングで再試行しますか？', async () => {
    appendLog(`予約 ${id} を次の投稿枠へ戻しています...`);
    try {
      const res = await fetch(`${schedulePath(id)}/requeue`, { method: 'POST' });
      if (res.status === 409) {
        showToast('投稿済みのため再試行できません', 'warning');
        appendLog(`予約 ${id} は投稿済みのため再試行できません`, true);
        return;
      }
      if (!res.ok) throw new Error(`サーバーがエラーを返しました（HTTP ${res.status}）`);
      const post = await res.json();
      const when = new Date(post.scheduled_at).toLocaleString('ja-JP');
      showToast(`再試行を予約しました（${when}）`, 'success');
      appendLog(`予約 ${id} を ${when} に再設定しました`);
      await loadSchedules();
    } catch (err) {
      showToast('再試行の予約に失敗しました', 'error');
      appendLog(`予約 ${id} の再試行に失敗しました: ${err.message}`, true);
    }
  });
}

function postNow(id) {
  return runExclusive('この予約を今すぐ投稿しますか？', async () => {
    appendLog(`予約 ${id} を今すぐ投稿しています...`);
    try {
      const res = await fetch(`${schedulePath(id)}/post-now`, { method: 'POST' });
      if (!res.ok) throw new Error(`サーバーがエラーを返しました（HTTP ${res.status}）`);
      const data = await res.json();
      if (data.success) {
        // 再取得失敗時でも再投稿できないよう、ローカル状態を先に投稿済みへ更新する
        renderPosts(posts.map((p) => (p.id === id ? { ...p, status: '投稿済み' } : p)));
        showToast('投稿しました', 'success');
        appendLog(`予約 ${id} をすべての投稿先に投稿しました`);
      } else {
        showToast('一部の投稿先で失敗しました', 'error');
        appendLog(`予約 ${id} で失敗した投稿先があります。詳細:`, true);
        (data.results ?? []).forEach((r, i) => {
          if (!r.success) appendLog(`投稿先 ${i + 1} 件目: ${r.error_message}`, true);
        });
      }
      await loadSchedules();
    } catch (err) {
      showToast('通信に失敗しました', 'error');
      appendLog(`予約 ${id} の投稿に失敗しました: ${err.message}`, true);
    }
  });
}

// 1件削除する。204 だけを成功とし、本文は読まない
async function deleteOne(id) {
  try {
    const res = await fetch(schedulePath(id), { method: 'DELETE' });
    if (res.status === 204) return true;
    appendLog(`予約 ${id} の削除に失敗しました（HTTP ${res.status}）`, true);
  } catch (err) {
    appendLog(`予約 ${id} の削除に失敗しました: ${err.message}`, true);
  }
  return false;
}

async function requeueOne(id) {
  try {
    const res = await fetch(`${schedulePath(id)}/requeue`, { method: 'POST' });
    if (res.ok) return true;
    appendLog(`予約 ${id} の再試行に失敗しました（HTTP ${res.status}）`, true);
  } catch (err) {
    appendLog(`予約 ${id} の再試行に失敗しました: ${err.message}`, true);
  }
  return false;
}

// サーバーは1件ずつ空き枠を割り当てるため順番に呼ぶ。失敗しても残りは続ける
async function runSequentially(targets, action) {
  let ok = 0;
  for (const post of targets) {
    if (await action(post.id)) ok++;
  }
  return ok;
}

const resultVariant = (ok, total) => (ok === total ? 'success' : 'warning');

function deleteSchedule(id) {
  return runExclusive('この予約を削除しますか？この操作は取り消せません。', async () => {
    const row = findRow(id);
    const neighborIds = [row?.nextElementSibling, row?.previousElementSibling].filter(Boolean).map((li) => li.dataset.id);
    if (!(await deleteOne(id))) {
      showToast('予約の削除に失敗しました', 'error');
      return;
    }
    showToast('予約を削除しました', 'success');
    appendLog(`予約 ${id} を削除しました`);
    await loadSchedules({ restoreFocus: true, neighborIds });
  });
}

function bulkRequeue() {
  const selected = selectedPosts();
  const targets = selected.filter((post) => post.status === '失敗');
  if (targets.length === 0) {
    showToast('再試行できるのは失敗した予約だけです', 'info');
    return;
  }
  const skipped = selected.length - targets.length;
  const note = skipped > 0 ? `（失敗以外の ${skipped} 件は対象外）` : '';
  const question = `${targets.length} 件を次のタイミングで再試行しますか？${note}`;
  return runExclusive(question, async () => {
    const ok = await runSequentially(targets, requeueOne);
    showToast(`${ok} / ${targets.length} 件の再試行を予約しました`, resultVariant(ok, targets.length));
    appendLog(`一括再試行が完了しました: ${ok} / ${targets.length} 件`);
    await loadSchedules({ restoreFocus: true });
  });
}

function bulkDelete() {
  const targets = selectedPosts();
  if (targets.length === 0) return;
  const question = `選択した ${targets.length} 件の予約を削除しますか？この操作は取り消せません。`;
  return runExclusive(question, async () => {
    const ok = await runSequentially(targets, deleteOne);
    showToast(`${ok} / ${targets.length} 件を削除しました`, resultVariant(ok, targets.length));
    appendLog(`一括削除が完了しました: ${ok} / ${targets.length} 件`);
    await loadSchedules({ restoreFocus: true });
  });
}

function cleanupPosted() {
  const targets = posts.filter((post) => isPostedStatus(post.status));
  if (targets.length === 0) {
    showToast('整理できる投稿済みの予約はありません', 'info');
    return;
  }
  const question = `投稿済みの予約 ${targets.length} 件を削除しますか？この操作は取り消せません。`;
  return runExclusive(question, async () => {
    appendLog(`投稿済みの予約 ${targets.length} 件の整理を開始します...`);
    const ok = await runSequentially(targets, deleteOne);
    showToast(`${ok} / ${targets.length} 件を整理しました`, resultVariant(ok, targets.length));
    appendLog(`整理が完了しました: ${ok} 件を削除`);
    await loadSchedules({ restoreFocus: true });
  });
}

function onListClick(event) {
  const button = event.target.closest('button[data-action]');
  if (!button) return;
  const { id } = button.closest('li.schedule-item').dataset;
  const { action } = button.dataset;

  if (action === 'requeue') requeue(id);
  else if (action === 'post-now') postNow(id);
  else if (action === 'delete') deleteSchedule(id);
  else if (action === 'edit') {
    if (busy) { showToast(BUSY_MESSAGE, 'warning'); return; }
    const post = posts.find((p) => p.id === id);
    if (post) openEdit(post, { accounts: currentAccounts, onSaved: async () => { await loadSchedules(); restoreEditFocus(id); }, runExclusive: runWithBusy, onClosed: restoreEditFocus });
  }
}

/** 予約一覧の操作を結線し、初回の読み込みを行う */
export function initSchedules({ accounts }) {
  currentAccounts = accounts;
  initEdit();

  const list = byId('schedules-list');
  list.addEventListener('click', onListClick);
  list.addEventListener('change', updateSelection);
  byId('refresh-btn').addEventListener('click', () => loadSchedules());
  byId('select-all').addEventListener('change', toggleSelectAll);
  byId('bulk-requeue-btn').addEventListener('click', bulkRequeue);
  byId('bulk-delete-btn').addEventListener('click', bulkDelete);
  byId('cleanup-btn').addEventListener('click', cleanupPosted);

  loadSchedules();
}
