import { apiGet, apiPost, apiPatch, apiDelete } from './client';
import type { WebhookSubscription } from './types';

const key = (value: string) => encodeURIComponent(value);

export function listWebhooks() {
  return apiGet<WebhookSubscription[]>('/webhooks');
}

export function createWebhook(input: { channel_type: string; url: string; secret?: string; events: string[]; project_ids: string[] }) {
  return apiPost<WebhookSubscription>('/webhooks', input);
}

/** 更新订阅。URL 与平台不可改（换地址 = 新建订阅）。secret 三态：不传 = 不变；'' = 清除加签；有值 = 轮换密钥。 */
export function updateWebhook(id: string, input: { events?: string[]; project_ids?: string[]; secret?: string; is_active?: boolean }) {
  return apiPatch<WebhookSubscription>(`/webhooks/${key(id)}`, input);
}

export function deleteWebhook(id: string) {
  return apiDelete<{ message: string }>(`/webhooks/${key(id)}`);
}

export function testWebhook(id: string) {
  return apiPost<{ message: string }>(`/webhooks/${key(id)}/test`, {});
}
