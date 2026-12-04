import { apiGet, apiPatch, apiPost } from './client';

export type NotificationSettings = {
  email: string | null;
  email_notify_enabled: boolean;
  smtp_configured: boolean;
};

export type SmtpConfigView = {
  enabled: boolean;
  host: string;
  port: number | null;
  username: string | null;
  password: string | null;
  from: string;
  from_name: string | null;
  tls: boolean;
  has_password: boolean;
};

export type SmtpConfigInput = {
  enabled: boolean;
  host: string;
  port?: number | null;
  username?: string | null;
  password?: string | null;
  from: string;
  from_name?: string | null;
  tls?: boolean | null;
};

/** 读我的邮件通知偏好 */
export function getMyNotificationSettings() {
  return apiGet<NotificationSettings>('/me/notification-settings');
}

/** 写我的邮件通知偏好（布尔开关，范围与站内通知一致） */
export function updateMyNotificationSettings(email_notify_enabled: boolean) {
  return apiPatch<NotificationSettings>('/me/notification-settings', { email_notify_enabled });
}

/** 读 SMTP 配置（密码 masked，仅超管） */
export function getSmtpConfig() {
  return apiGet<SmtpConfigView>('/admin/smtp');
}

/** 写 SMTP 配置（password 为空/掩码 = 保留原值，仅超管） */
export function updateSmtpConfig(input: SmtpConfigInput) {
  return apiPatch<SmtpConfigView>('/admin/smtp', input);
}

/** 测试 SMTP 连接：给指定邮箱发一封测试邮件（仅超管） */
export function testSmtp(to_email: string) {
  return apiPost<{ message: string }>('/admin/smtp/test', { to_email });
}