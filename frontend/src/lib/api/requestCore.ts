/**
 * 请求超时内核（2026-11-22）。
 *
 * 独立成模块、不依赖 SvelteKit / session，是为了能用 node 原生 test runner 直接测。
 * client.ts 从这里 re-export ApiClientError，历史 import 路径 `$lib/api/client` 不变。
 *
 * 边界（重要）：这里只管朴捷自己的业务 API（项目/任务/wiki/统计/审计）。
 * agent 会话与长轮询在 agentd/ui-app，不走本模块 —— 不给 agent 的 session/prompt 加执行超时。
 */

export class ApiClientError extends Error {
  readonly status: number;
  readonly code: string;

  constructor(status: number, code: string, message: string) {
    super(message);
    this.name = 'ApiClientError';
    this.status = status;
    this.code = code;
  }
}

/** 默认 30s；慢接口（导出 / 外网检查）显式放宽，见各 api 模块。 */
export const DEFAULT_TIMEOUT_MS = 30_000;
/** 大文件传输（日志/附件/wiki 导出、用户导入、wiki 图片文件上传），客户机慢网络下可能超过 30s。 */
export const DOWNLOAD_TIMEOUT_MS = 5 * 60_000;
/** 401 刷新令牌本该很快，挂住更要快速失败。 */
export const REFRESH_TIMEOUT_MS = 10_000;
/** 更新检查要连外网拉签名清单。 */
export const UPDATE_CHECK_TIMEOUT_MS = 15_000;

/** 超时专有的错误码，供调用方区分（UI 侧统一由 toastErr 显示 message）。 */
export const TIMEOUT_CODE = 'timeout';

/**
 * 带超时的 fetch。三种出口都收敛到这里：
 * 1. 正常返回 → 原样回 Response
 * 2. 超时 → 抛 ApiClientError(408, 'timeout', 中文文案)，全仓 toastErr 自动可读
 * 3. 调用方主动 abort（外部 signal）→ 原样抛 AbortError，不冒充超时
 *
 * 为什么不用 `AbortSignal.any([signal, AbortSignal.timeout(ms)])`：那是 Node 20+/较新浏览器的
 * API，桌面 webview 未必有；手写 AbortController 转发，兼容面更宽，也便于区分「谁 abort 的」。
 */
export async function fetchWithTimeout(
  url: string,
  init: RequestInit,
  timeoutMs: number
): Promise<Response> {
  const controller = new AbortController();
  let timedOut = false;
  const timer = setTimeout(() => {
    timedOut = true;
    controller.abort();
  }, timeoutMs);

  const external = init.signal;
  const relay = () => controller.abort();
  if (external) {
    if (external.aborted) controller.abort();
    else external.addEventListener('abort', relay, { once: true });
  }

  try {
    return await fetch(url, { ...init, signal: controller.signal });
  } catch (err) {
    if (timedOut) throw new ApiClientError(408, TIMEOUT_CODE, '请求超时，请稍后重试');
    throw err; // 外部主动取消：保留 AbortError，附件预览等组件靠它区分
  } finally {
    clearTimeout(timer);
    external?.removeEventListener('abort', relay);
  }
}
