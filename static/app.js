import { resolveSnsAccounts, shouldOpenHelp } from './core.js';
import { showToast, appendLog } from './ui.js';
import { initCompose } from './compose.js';
import { initSchedules, loadSchedules } from './schedules.js';

const helpButton = document.getElementById('keyboard-help-btn');
const helpDialog = document.getElementById('keyboard-help');
const shortcutCheckbox = document.getElementById('help-shortcut-enabled');
let lastFocused = null;

// ボタンとキー操作で同じダイアログを開く。
function openHelp() {
  if (!helpDialog || helpDialog.open) return;
  lastFocused = document.activeElement;
  helpDialog.showModal();
}

helpButton?.addEventListener('click', openHelp);

// ダイアログを閉じたら、開く前の場所へフォーカスを戻す。
helpDialog?.addEventListener('close', () => {
  const target = lastFocused;
  if (target === document.body || target === null) {
    lastFocused = null;
    return;
  }

  if (
    target.isConnected &&
    !target.disabled &&
    typeof target.focus === 'function'
  ) {
    target.focus();
  } else {
    document.getElementById('keyboard-help-btn')?.focus();
  }
  lastFocused = null;
});

document.addEventListener('keydown', (event) => {
  if (
    shouldOpenHelp(event, {
      enabled: Boolean(shortcutCheckbox?.checked),
      dialogOpen: Boolean(document.querySelector('dialog[open]')),
    })
  ) {
    event.preventDefault();
    openHelp();
  }
});

// バージョン表示は設定取得と並行して更新する。
async function loadVersion() {
  try {
    const res = await fetch('/api/version');
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const v = await res.json();
    const el = document.getElementById('version-info');
    if (!el) return;

    if (v.update_available && v.latest) {
      el.textContent = `v${v.current}（新しい v${v.latest} があります）`;
      el.classList.add('has-update');
      el.title = `新しいバージョン v${v.latest} が公開されています（確認: ${v.checked_at || '不明'}）`;
    } else {
      el.textContent = `v${v.current}`;
      el.classList.remove('has-update');
      el.title = v.checked_at
        ? `最新です（確認: ${v.checked_at}）`
        : '稼働中のバージョン（更新確認は未完了）';
    }
  } catch (error) {
    console.warn('version check unavailable:', error);
  }
}

void loadVersion();

// 設定に失敗しても予約一覧の初期化を続ける。
async function loadConfig() {
  let data;
  try {
    const res = await fetch('/api/config');
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    data = await res.json();
  } catch (error) {
    const message = '設定の読み込みに失敗しました';
    showToast(message, 'error');
    appendLog(message, true);
    const blogName = document.getElementById('blog-name');
    if (blogName) blogName.textContent = message;
    initCompose({
      accounts: null,
      aiNote: '',
      onScheduled: () => loadSchedules(),
    });
    initSchedules({ accounts: [] });
    return;
  }

  const blogName = document.getElementById('blog-name');
  if (blogName) blogName.textContent = data.blog_name ?? '';
  const accounts = resolveSnsAccounts(data);
  initCompose({
    accounts,
    aiNote: data.ai_generated_note || '',
    onScheduled: () => loadSchedules(),
  });
  initSchedules({ accounts });
}

await loadConfig();
