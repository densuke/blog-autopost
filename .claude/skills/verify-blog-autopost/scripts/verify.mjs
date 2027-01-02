#!/usr/bin/env node
// 実投稿が起きない隔離環境で blog-autopost を動かす。
//
//   verify.mjs up                    環境を作って起動し、<run-dir> を表示する
//   verify.mjs doctor <run-dir>      隔離が効いているかを含めて点検する
//   verify.mjs cli <run-dir> ARGS    同じ隔離の中で CLI を実行する
//   verify.mjs down <run-dir>        停止して片付ける（evidence/ は残す）
//
// shortcut: 隔離に macOS の sandbox-exec を使うため他の OS では起動を拒否する。
//           Linux で必要になったら network namespace などへの対応を足す。
import { execFileSync, spawn, spawnSync } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import {
  existsSync, mkdirSync, mkdtempSync, openSync, readFileSync, realpathSync, rmSync, symlinkSync, writeFileSync,
} from 'node:fs';
import { createServer } from 'node:net';
import { tmpdir } from 'node:os';
import { basename, dirname, join } from 'node:path';
import { setTimeout as sleep } from 'node:timers/promises';
import { fileURLToPath } from 'node:url';

const scripts = dirname(fileURLToPath(import.meta.url));
const repo = realpathSync(join(scripts, '../../../..'));
const PREFIX = 'blog-autopost-verify-';

function fail(message) {
  console.error(`error: ${message}`);
  process.exit(1);
}

async function waitFor(what, probe, timeoutMs = 15000) {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await probe()) return;
    await sleep(100);
  }
  throw new Error(`${what} を待ちましたが ${timeoutMs}ms で打ち切りました`);
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = createServer();
    server.once('error', reject);
    server.listen(0, '0.0.0.0', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

// 後に書いた規則が優先される。通信は偽 SNS のポートだけ、config.yml は検証用だけを許す。
function sandboxProfile(runDir, stubPort) {
  return `(version 1)
(allow default)
(deny network-outbound)
(allow network-outbound (remote ip "localhost:${stubPort}"))
(deny file-write* (subpath ${JSON.stringify(repo)}))
(deny file-read-data (regex #"/config\\.yml$"))
(allow file-read-data (literal ${JSON.stringify(join(runDir, 'config.yml'))}))
`;
}

function appConfig(stubPort, password) {
  const stub = `http://127.0.0.1:${stubPort}`;
  return `blog:
  - name: "verify-feed"
    feed_url: "${stub}/feed.xml"
sns:
  - type: mastodon
    name: "stub-mastodon"
    instance_url: "${stub}"
    access_token: "dummy"
  - type: misskey
    name: "stub-misskey"
    instance_url: "${stub}"
    access_token: "dummy"
web_auth:
  username: "verify"
  password: "${password}"
  secret_key: "${randomBytes(24).toString('hex')}"
default_allowed_timings:
  - ["*", ["09:00", "12:00", "18:00"]]
`;
}

function feed(stubPort) {
  return `<?xml version="1.0" encoding="UTF-8"?>
<rss version="2.0"><channel><title>verify-feed</title><link>http://127.0.0.1:${stubPort}/</link><description>verify</description>
<item><title>検証記事1</title><link>http://127.0.0.1:${stubPort}/articles/1</link><guid>verify-1</guid><pubDate>Fri, 01 Jan 2027 00:00:00 +0000</pubDate><description>本文</description></item>
</channel></rss>
`;
}

// 利用者の環境変数（SNS_TOKEN やプロキシ設定など）を引き継がない
const cleanEnv = (runDir) => ({
  PATH: '/usr/bin:/bin', HOME: runDir, LANG: 'ja_JP.UTF-8', TZ: 'Asia/Tokyo', NO_PROXY: '*',
});

const sandboxed = (runDir, command) => ['-f', join(runDir, 'sandbox.sb'), ...command];

const appCommand = (runDir, args) => [
  join(runDir, 'blog-autopost-rs'), '--config', join(runDir, 'config.yml'), ...args,
];

function openRun(arg) {
  if (!arg || !existsSync(join(arg, 'state.json'))) fail('up が表示した <run-dir> を指定してください');
  const runDir = realpathSync(arg);
  if (!basename(runDir).startsWith(PREFIX)) fail(`検証用のディレクトリではありません: ${runDir}`);
  return { runDir, state: JSON.parse(readFileSync(join(runDir, 'state.json'), 'utf8')) };
}

// PID の使い回しで無関係なプロセスを触らないよう、コマンドラインで自分のものか確かめる
function isOurs(pid, runDir) {
  const { stdout } = spawnSync('/bin/ps', ['-p', String(pid), '-o', 'command='], { encoding: 'utf8' });
  return stdout.includes(runDir);
}

async function stop(pid, runDir) {
  if (!pid || !isOurs(pid, runDir)) return;
  process.kill(pid, 'SIGTERM');
  await waitFor(`PID ${pid} の終了`, () => !isOurs(pid, runDir), 5000);
}

async function up() {
  if (process.platform !== 'darwin') fail('sandbox-exec が必要なため macOS 以外では起動しません');
  execFileSync('cargo', ['build', '--locked'], { cwd: repo, stdio: ['ignore', 'inherit', 'inherit'] });
  const metadata = execFileSync('cargo', ['metadata', '--no-deps', '--format-version', '1'], { cwd: repo, encoding: 'utf8' });

  const runDir = realpathSync(mkdtempSync(join(tmpdir(), PREFIX)));
  const pids = {};
  try {
    mkdirSync(join(runDir, 'evidence'));
    mkdirSync(join(runDir, 'data'));
    writeFileSync(join(runDir, 'evidence', 'sns.jsonl'), '');
    // 検証中の再ビルドで実行ファイルが入れ替わらないよう複製する
    execFileSync('/bin/cp', [join(JSON.parse(metadata).target_directory, 'debug', 'blog-autopost-rs'), runDir]);
    symlinkSync(join(repo, 'static'), join(runDir, 'static'));

    const launch = (command, args, log, options) => {
      const fd = openSync(join(runDir, 'evidence', log), 'a');
      const child = spawn(command, args, { detached: true, stdio: ['ignore', fd, fd], ...options });
      child.unref();
      return child.pid;
    };

    pids.stub = launch(process.execPath, [join(scripts, 'stub-sns.mjs'), runDir], 'stub.log', {});
    const portFile = join(runDir, 'stub.port');
    await waitFor('偽 SNS の起動', () => existsSync(portFile) && readFileSync(portFile, 'utf8') !== '');
    const stubPort = Number(readFileSync(portFile, 'utf8'));

    const password = randomBytes(12).toString('hex');
    writeFileSync(join(runDir, 'password'), password, { mode: 0o600 });
    writeFileSync(join(runDir, 'config.yml'), appConfig(stubPort, password), { mode: 0o600 });
    writeFileSync(join(runDir, 'feed.xml'), feed(stubPort));
    writeFileSync(join(runDir, 'sandbox.sb'), sandboxProfile(runDir, stubPort));

    const appPort = await freePort();
    pids.app = launch(
      '/usr/bin/sandbox-exec',
      sandboxed(runDir, appCommand(runDir, ['serve', '--port', String(appPort)])),
      'app.log',
      { cwd: runDir, env: cleanEnv(runDir) },
    );
    const url = `http://127.0.0.1:${appPort}`;
    await waitFor('Web UI の起動', () => fetch(`${url}/login`).then((r) => r.ok, () => false));

    const git = (...args) => execFileSync('git', args, { cwd: repo, encoding: 'utf8' }).trim();
    const state = {
      url, stubPort, appPort, pids, commit: git('rev-parse', '--short', 'HEAD'), dirty: git('status', '--porcelain') !== '',
    };
    writeFileSync(join(runDir, 'state.json'), JSON.stringify(state, null, 2));
    console.log(`RUN=${runDir}\nURL=${url}`);
  } catch (error) {
    await stop(pids.app, runDir);
    await stop(pids.stub, runDir);
    fail(`${error.message}（ログ: ${join(runDir, 'evidence')}）`);
  }
}

async function doctor(arg) {
  const { runDir, state } = openRun(arg);
  const inSandbox = (command) => spawnSync('/usr/bin/sandbox-exec', sandboxed(runDir, command), {
    cwd: runDir, env: cleanEnv(runDir), encoding: 'utf8',
  });
  // 接続結果のエラーコードを返す。EPERM は圏外ではなく隔離による拒否を意味する
  const connect = (host, port) => inSandbox([process.execPath, '-e', `
    const s = require('node:net').connect(${port}, '${host}');
    s.setTimeout(3000, () => { console.log('TIMEOUT'); process.exit(); });
    s.on('connect', () => { console.log('OK'); process.exit(); });
    s.on('error', (e) => { console.log(e.code); process.exit(); });`]).stdout.trim();

  const probe = join(runDir, 'probe');
  mkdirSync(probe, { recursive: true });
  writeFileSync(join(probe, 'config.yml'), 'probe');
  const writeProbe = join(repo, '.verify-write-probe');
  const listeners = spawnSync('/usr/sbin/lsof', ['-nP', '-t', `-iTCP:${state.appPort}`, '-sTCP:LISTEN'], { encoding: 'utf8' }).stdout.trim().split('\n');

  const checks = [
    ['アプリが動いている', isOurs(state.pids.app, runDir)],
    ['偽 SNS が動いている', isOurs(state.pids.stub, runDir)],
    ['待ち受けポートがこの検証のもの', listeners.length === 1 && listeners[0] === String(state.pids.app)],
    ['ログイン画面が返る', await fetch(`${state.url}/login`).then((r) => r.ok, () => false)],
    // 192.0.2.1 は文書用の予約アドレスで、実在の相手には届かない
    ['外部への通信が拒否される', connect('192.0.2.1', 443) === 'EPERM'],
    ['偽 SNS 以外のローカル通信が拒否される', connect('127.0.0.1', state.appPort) === 'EPERM'],
    ['偽 SNS へは通信できる', connect('127.0.0.1', state.stubPort) === 'OK'],
    ['検証用以外の config.yml を読めない', inSandbox(['/bin/cat', join(probe, 'config.yml')]).status !== 0],
    ['検証用の config.yml は読める', inSandbox(['/bin/cat', join(runDir, 'config.yml')]).status === 0],
    ['リポジトリへ書き込めない', inSandbox(['/usr/bin/touch', writeProbe]).status !== 0 && !existsSync(writeProbe)],
  ];
  rmSync(writeProbe, { force: true });
  for (const [name, ok] of checks) console.log(`${ok ? 'ok' : 'NG'}  ${name}`);
  console.log(`commit ${state.commit}${state.dirty ? ' (未コミットの変更あり)' : ''}  ${state.url}`);
  if (checks.some(([, ok]) => !ok)) fail('点検に失敗しました。この環境は使わず down してください');
}

function cli(arg, args) {
  const { runDir } = openRun(arg);
  const { status } = spawnSync('/usr/bin/sandbox-exec', sandboxed(runDir, appCommand(runDir, args)), {
    cwd: runDir, env: cleanEnv(runDir), stdio: 'inherit',
  });
  process.exitCode = status ?? 1;
}

async function down(arg) {
  const { runDir, state } = openRun(arg);
  await stop(state.pids.app, runDir);
  await stop(state.pids.stub, runDir);
  // 証拠だけを残す。static はリンクなので、消えるのはリンクだけ
  for (const name of [
    'static', 'data', 'probe', 'blog-autopost-rs', 'config.yml', 'password', 'feed.xml', 'sandbox.sb', 'stub.port', 'state.json',
  ]) rmSync(join(runDir, name), { recursive: true, force: true });
  console.log(`evidence: ${join(runDir, 'evidence')}`);
}

const [command, runArg, ...rest] = process.argv.slice(2);
const commands = { up, doctor: () => doctor(runArg), cli: () => cli(runArg, rest), down: () => down(runArg) };
if (!Object.hasOwn(commands, command ?? '')) fail('使い方: verify.mjs up | doctor <run-dir> | cli <run-dir> ARGS... | down <run-dir>');
await commands[command]();
