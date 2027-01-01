/*
 * テーマ共通スクリプト（ダッシュボード・ログイン画面で共有）
 *
 * <head> 先頭で同期読み込みし、初回描画前に data-theme を確定させる。
 * グローバル空間へ変数や関数を公開しない。
 */
(function () {
  var KEY = 'blog-autopost-theme';
  var mq = typeof matchMedia === 'function'
    ? matchMedia('(prefers-color-scheme: dark)')
    : null;

  function normalizePref(value) {
    return value === 'light' || value === 'dark' ? value : 'auto';
  }

  function readPref() {
    try {
      return normalizePref(localStorage.getItem(KEY));
    } catch (err) {
      return 'auto';
    }
  }

  function savePref(pref) {
    try {
      localStorage.setItem(KEY, pref);
    } catch (err) {
      console.warn('テーマ設定の保存に失敗しました:', err);
    }
  }

  function resolveDark(pref) {
    if (pref === 'dark') return true;
    if (pref === 'light') return false;
    return Boolean(mq && mq.matches);
  }

  function syncButtons(pref) {
    var buttons = document.querySelectorAll('[data-theme-value]');
    for (var i = 0; i < buttons.length; i += 1) {
      var val = buttons[i].getAttribute('data-theme-value');
      buttons[i].setAttribute('aria-pressed', val === pref ? 'true' : 'false');
    }
  }

  function applyTheme(pref) {
    var root = document.documentElement;
    root.setAttribute('data-theme-pref', pref);
    root.setAttribute('data-theme', resolveDark(pref) ? 'dark' : 'light');
    syncButtons(pref);
  }

  var currentPref = readPref();
  applyTheme(currentPref);

  if (mq && typeof mq.addEventListener === 'function') {
    mq.addEventListener('change', function () {
      if (currentPref === 'auto') {
        applyTheme('auto');
      }
    });
  }

  document.addEventListener('DOMContentLoaded', function () {
    var buttons = document.querySelectorAll('[data-theme-value]');
    for (var i = 0; i < buttons.length; i += 1) {
      buttons[i].addEventListener('click', function (event) {
        var nextPref = normalizePref(event.currentTarget.getAttribute('data-theme-value'));
        currentPref = nextPref;
        savePref(nextPref);
        applyTheme(nextPref);
      });
    }
    syncButtons(currentPref);
  });
})();
