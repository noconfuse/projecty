import { test } from 'node:test';
import assert from 'node:assert/strict';
import {
  ApiClientError,
  fetchWithTimeout,
  TIMEOUT_CODE,
  DEFAULT_TIMEOUT_MS,
  DOWNLOAD_TIMEOUT_MS,
  REFRESH_TIMEOUT_MS,
  UPDATE_CHECK_TIMEOUT_MS
} from './requestCore.ts';

function okResponse(body = 'ok'): Response {
  return new Response(body, { status: 200, headers: { 'Content-Type': 'text/plain' } });
}

test('超时档位符合约定：默认 30s、下载 5min、刷新 10s、更新检查 15s', () => {
  assert.equal(DEFAULT_TIMEOUT_MS, 30_000);
  assert.equal(DOWNLOAD_TIMEOUT_MS, 300_000);
  assert.equal(REFRESH_TIMEOUT_MS, 10_000);
  assert.equal(UPDATE_CHECK_TIMEOUT_MS, 15_000);
});

test('正常请求原样返回 Response，并把 signal 透传给 fetch', async () => {
  const original = globalThis.fetch;
  let seenSignal: AbortSignal | undefined;
  globalThis.fetch = (async (_url, init) => {
    seenSignal = init?.signal as AbortSignal;
    return okResponse();
  }) as typeof fetch;
  try {
    const res = await fetchWithTimeout('/x', {}, 1000);
    assert.equal(await res.text(), 'ok');
    assert.ok(seenSignal, '应给 fetch 装上内部 controller 的 signal');
    assert.equal(seenSignal!.aborted, false, '正常结束时不应被 abort');
  } finally {
    globalThis.fetch = original;
  }
});

test('fetch 挂住到点 → 408/timeout，message 是中文（toastErr 直接可读）', async () => {
  const original = globalThis.fetch;
  // 不主动回包，但监听 abort 后 reject —— 模拟真实 fetch 被 AbortController 取消的行为，
  // 避免遗留 pending promise 拖住 node test runner 的事件循环。
  globalThis.fetch = ((_url, init) => new Promise<Response>((_resolve, reject) => {
    const signal = init?.signal as AbortSignal;
    signal.addEventListener('abort', () => {
      const e = new Error('aborted');
      e.name = 'AbortError';
      reject(e);
    }, { once: true });
  })) as typeof fetch;
  try {
    await assert.rejects(
      fetchWithTimeout('/x', {}, 20),
      (err: unknown) => {
        assert.ok(err instanceof ApiClientError);
        assert.equal(err.status, 408);
        assert.equal(err.code, TIMEOUT_CODE);
        assert.equal(err.message, '请求超时，请稍后重试');
        return true;
      }
    );
  } finally {
    globalThis.fetch = original;
  }
});

test('调用方主动 abort → 原样抛 AbortError，不冒充 timeout', async () => {
  const original = globalThis.fetch;
  globalThis.fetch = ((_url, init) => new Promise<Response>((_resolve, reject) => {
    const signal = init?.signal as AbortSignal;
    signal.addEventListener('abort', () => {
      const e = new Error('aborted by caller');
      e.name = 'AbortError';
      reject(e);
    }, { once: true });
  })) as typeof fetch;
  const controller = new AbortController();
  try {
    const pending = fetchWithTimeout('/x', { signal: controller.signal }, 5000);
    controller.abort();
    await assert.rejects(pending, (err: unknown) => {
      assert.equal((err as Error).name, 'AbortError');
      assert.equal(err instanceof ApiClientError, false);
      return true;
    });
  } finally {
    globalThis.fetch = original;
  }
});

test('外部 signal 已 aborted 时立即中止，不等超时', async () => {
  const original = globalThis.fetch;
  let called = false;
  globalThis.fetch = ((_url, init) => new Promise<Response>((_resolve, reject) => {
    called = true;
    const signal = init?.signal as AbortSignal;
    const e = new Error('aborted');
    e.name = 'AbortError';
    if (signal.aborted) reject(e);
    else signal.addEventListener('abort', () => reject(e), { once: true });
  })) as typeof fetch;
  const controller = new AbortController();
  controller.abort();
  try {
    await assert.rejects(fetchWithTimeout('/x', { signal: controller.signal }, 5000), (err: unknown) => {
      assert.equal((err as Error).name, 'AbortError');
      return true;
    });
    assert.equal(called, true);
  } finally {
    globalThis.fetch = original;
  }
});

test('超时后定时器被清理，不会误伤后续请求', async () => {
  const original = globalThis.fetch;
  let n = 0;
  globalThis.fetch = (async () => { n += 1; return okResponse(); }) as typeof fetch;
  try {
    // 短超时但 fetch 立即返回：不应抛超时
    for (let i = 0; i < 3; i += 1) {
      const res = await fetchWithTimeout('/x', {}, 50);
      assert.equal(await res.text(), 'ok');
    }
    assert.equal(n, 3);
  } finally {
    globalThis.fetch = original;
  }
});
