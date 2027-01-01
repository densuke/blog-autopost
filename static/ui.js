const toastTimers = new Map();

export function showToast(message, variant = 'info') {
  const laneId = variant === 'error' ? 'toast-error' : 'toast-status';
  const lane = document.getElementById(laneId);
  if (!lane) return;

  const timers = toastTimers.get(laneId) ?? { leave: null, remove: null };
  clearTimeout(timers.leave);
  clearTimeout(timers.remove);

  const toast = document.createElement('div');
  toast.classList.add('toast');
  toast.dataset.variant = variant;
  toast.textContent = message;
  lane.replaceChildren(toast);

  timers.leave = setTimeout(() => {
    toast.classList.add('is-leaving');
    timers.remove = setTimeout(() => {
      if (toast.isConnected) toast.remove();
      timers.leave = null;
      timers.remove = null;
    }, 300);
  }, 3000);
  toastTimers.set(laneId, timers);
}

export function appendLog(message, isError = false) {
  const logArea = document.getElementById('log-area');
  if (!logArea) return;

  const entry = document.createElement('div');
  entry.classList.add('log-entry');
  if (isError) entry.dataset.level = 'error';
  entry.textContent = `[${new Date().toLocaleTimeString()}] ${isError ? 'エラー: ' : ''}${message}`;
  logArea.append(entry);
  logArea.scrollTop = logArea.scrollHeight;
}

export function renderSnsCheckboxes(container, accounts, { name, isChecked }) {
  if (!Array.isArray(accounts) || accounts.length === 0) {
    const empty = document.createElement('p');
    empty.classList.add('text-muted');
    empty.textContent = 'config.yml に有効なSNSがありません';
    container.replaceChildren(empty);
    return;
  }

  const choices = document.createDocumentFragment();
  for (const account of accounts) {
    const label = document.createElement('label');
    label.classList.add('tap');
    const input = document.createElement('input');
    input.type = 'checkbox';
    input.name = name;
    input.value = account.name;
    input.checked = Boolean(isChecked(account));
    const text = document.createElement('span');
    text.textContent = account.label;
    label.append(input, text);
    choices.append(label);
  }
  container.replaceChildren(choices);
}
