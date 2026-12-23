import { env } from '$env/dynamic/public';
import { session, type AuthSession } from '$lib/features/auth/session.svelte';
import {
  ApiClientError,
  fetchWithTimeout,
  DEFAULT_TIMEOUT_MS,
  DOWNLOAD_TIMEOUT_MS,
  REFRESH_TIMEOUT_MS
} from './requestCore';

// 对外路径保持 `$lib/api/client`：全仓 24 处 import 不用改。
export { ApiClientError } from './requestCore';

export const API_BASE_URL = (env.PUBLIC_API_BASE_URL || '/api/v1').replace(/\/$/, '');

export type ApiEnvelope<T> = {
  data: T;
  meta: { request_id: string };
};

/**
 * 乐观锁冲突（docs/21 第 4 层）：请求基于旧版本，后端回 409 / code `version_conflict`。
 * 唯一出口 —— 各页面的写操作 catch 里都用它判断「需要刷新后重试」。
 */
export function isVersionConflict(error: unknown): boolean {
  return error instanceof ApiClientError && error.code === 'version_conflict';
}

type UnknownRecord = Record<string, unknown>;

function isRecord(value: unknown): value is UnknownRecord {
  return typeof value === 'object' && value !== null;
}

function parseEnvelope<T>(value: unknown): ApiEnvelope<T> {
  if (!isRecord(value) || !('data' in value) || !isRecord(value.meta) || typeof value.meta.request_id !== 'string') {
    throw new ApiClientError(502, 'invalid_response', '服务器返回了无法识别的数据');
  }
  return { data: value.data as T, meta: { request_id: value.meta.request_id } };
}

async function parseError(response: Response): Promise<ApiClientError> {
  const body = (await response.json().catch(() => null)) as unknown;
  if (isRecord(body) && isRecord(body.data)) {
    const code = typeof body.data.code === 'string' ? body.data.code : 'api_error';
    const message = typeof body.data.message === 'string' ? body.data.message : `API 请求失败：${response.status}`;
    return new ApiClientError(response.status, code, message);
  }
  return new ApiClientError(response.status, 'api_error', `API 请求失败：${response.status}`);
}

/**
 * 读 JSON 响应体，非 JSON 时给一句人话。
 *
 * 不加这层的话，`response.json()` 会把浏览器原文抛出去
 * （`Unexpected token '<', "<!doctype "... is not valid JSON`），
 * 调用方 `toastErr(e)` 就把这句英文原样弹给用户 —— 接口不存在、被网关/SPA 兜底回页面时都会发生。
 */
async function readJson(response: Response): Promise<unknown> {
  const text = await response.text();
  try {
    return JSON.parse(text) as unknown;
  } catch {
    throw new ApiClientError(response.status, 'invalid_response', '服务器返回了无法识别的数据');
  }
}

let refreshPromise: Promise<boolean> | null = null;

async function refreshSession(): Promise<boolean> {
  if (!session.refreshToken) return false;
  if (!refreshPromise) {
    const refreshToken = session.refreshToken;
    refreshPromise = fetchWithTimeout(`${API_BASE_URL}/auth/refresh`, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ refresh_token: refreshToken })
    }, REFRESH_TIMEOUT_MS)
      .then(async (response) => {
        if (!response.ok) return false;
        const payload = parseEnvelope<AuthSession>(await readJson(response));
        session.set(payload.data);
        return true;
      })
      .catch(() => false)
      .finally(() => { refreshPromise = null; });
  }
  return refreshPromise;
}

async function request<T>(path: string, init: RequestInit = {}, allowRefresh = true, timeoutMs = DEFAULT_TIMEOUT_MS): Promise<ApiEnvelope<T>> {
  const headers = new Headers(init.headers);
  if (init.body && !(init.body instanceof FormData) && !headers.has('Content-Type')) headers.set('Content-Type', 'application/json');
  const token = headers.get('Authorization') ? null : session.accessToken;
  if (token) headers.set('Authorization', `Bearer ${token}`);

  const response = await fetchWithTimeout(`${API_BASE_URL}${path}`, { ...init, headers }, timeoutMs);
  if (response.status === 401 && allowRefresh && session.refreshToken && path !== '/auth/refresh') {
    const refreshed = await refreshSession();
    if (refreshed) return request<T>(path, init, false, timeoutMs);
    session.clear();
  }
  if (!response.ok) throw await parseError(response);
  return parseEnvelope<T>(await readJson(response));
}

export function apiGet<T>(path: string, token?: string, timeoutMs?: number): Promise<ApiEnvelope<T>> {
  return request<T>(path, { headers: token ? { Authorization: `Bearer ${token}` } : undefined }, true, timeoutMs);
}

export function apiPost<T>(path: string, body?: unknown, token?: string, timeoutMs?: number): Promise<ApiEnvelope<T>> {
  return request<T>(path, {
    method: 'POST',
    body: body === undefined ? undefined : JSON.stringify(body),
    headers: token ? { Authorization: `Bearer ${token}` } : undefined
  }, true, timeoutMs);
}

export function apiPatch<T>(path: string, body: unknown, token?: string, timeoutMs?: number): Promise<ApiEnvelope<T>> {
  return request<T>(path, {
    method: 'PATCH',
    body: JSON.stringify(body),
    headers: token ? { Authorization: `Bearer ${token}` } : undefined
  }, true, timeoutMs);
}

export function apiPut<T>(path: string, body: unknown, token?: string, timeoutMs?: number): Promise<ApiEnvelope<T>> {
  return request<T>(path, {
    method: 'PUT',
    body: JSON.stringify(body),
    headers: token ? { Authorization: `Bearer ${token}` } : undefined
  }, true, timeoutMs);
}

export function apiDelete<T>(path: string, token?: string, timeoutMs?: number): Promise<ApiEnvelope<T>> {
  return request<T>(path, {
    method: 'DELETE',
    headers: token ? { Authorization: `Bearer ${token}` } : undefined
  }, true, timeoutMs);
}

export async function apiDownload(path: string, token?: string, allowRefresh = true, timeoutMs = DOWNLOAD_TIMEOUT_MS): Promise<Blob> {
  const headers = new Headers(token ? { Authorization: `Bearer ${token}` } : undefined);
  if (!token && session.accessToken) headers.set('Authorization', `Bearer ${session.accessToken}`);
  const response = await fetchWithTimeout(`${API_BASE_URL}${path}`, { headers }, timeoutMs);
  if (response.status === 401 && allowRefresh && session.refreshToken) {
    const refreshed = await refreshSession();
    if (refreshed) return apiDownload(path, undefined, false, timeoutMs);
    session.clear();
  }
  if (!response.ok) throw await parseError(response);
  return response.blob();
}

/// 文本响应(附件内容预览等非 envelope 接口):与 apiDownload 同一套 Authorization 携带与 401 刷新。
export async function apiGetText(path: string, signal?: AbortSignal, token?: string, allowRefresh = true, timeoutMs = DOWNLOAD_TIMEOUT_MS): Promise<string> {
  const headers = new Headers(token ? { Authorization: `Bearer ${token}` } : undefined);
  if (!token && session.accessToken) headers.set('Authorization', `Bearer ${session.accessToken}`);
  const response = await fetchWithTimeout(`${API_BASE_URL}${path}`, { headers, signal }, timeoutMs);
  if (response.status === 401 && allowRefresh && session.refreshToken) {
    const refreshed = await refreshSession();
    if (refreshed) return apiGetText(path, signal, undefined, false, timeoutMs);
    session.clear();
  }
  if (!response.ok) throw await parseError(response);
  return response.text();
}

export type PageEnvelope<T> = { items: T[]; has_more: boolean };

/// 逐页翻到 `has_more` 为 false 拉齐全部页;50 页上限只防后端 has_more 恒 true 时无限翻页,不是产品上限。
export async function listAllPages<T>(
  fetchPage: (page: number, pageSize: number) => Promise<ApiEnvelope<PageEnvelope<T>>>,
  pageSize = 100
): Promise<T[]> {
  const all: T[] = [];
  for (let page = 1; page <= 50; page += 1) {
    const response = await fetchPage(page, pageSize);
    all.push(...response.data.items);
    if (!response.data.has_more) break;
  }
  return all;
}

export function apiUpload<T>(path: string, form: FormData, timeoutMs?: number): Promise<ApiEnvelope<T>> {
  return request<T>(path, { method: 'POST', body: form }, true, timeoutMs);
}

/// 二进制请求体(分片上传):request 会给非 FormData body 强设 JSON Content-Type,故单独实现。
export async function apiPutBinary<T>(
  path: string,
  body: Blob,
  extraHeaders: Record<string, string> = {},
  signal?: AbortSignal,
  allowRefresh = true,
  timeoutMs = DOWNLOAD_TIMEOUT_MS
): Promise<ApiEnvelope<T>> {
  const headers = new Headers({ 'Content-Type': 'application/octet-stream', ...extraHeaders });
  if (session.accessToken) headers.set('Authorization', `Bearer ${session.accessToken}`);
  const response = await fetchWithTimeout(`${API_BASE_URL}${path}`, { method: 'PUT', body, headers, signal }, timeoutMs);
  if (response.status === 401 && allowRefresh && session.refreshToken) {
    const refreshed = await refreshSession();
    if (refreshed) return apiPutBinary<T>(path, body, extraHeaders, signal, false, timeoutMs);
    session.clear();
  }
  if (!response.ok) throw await parseError(response);
  return parseEnvelope<T>(await readJson(response));
}
