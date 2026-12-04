import { apiGet, apiPost } from './client';
import type { TemplateView } from './types';

const key = (value: string) => encodeURIComponent(value);

export function listTemplates() {
  return apiGet<TemplateView[]>('/project-templates');
}

export function applyTemplate(
  templateId: string,
  input: { name: string; project_key: string; description?: string; primary_department_id?: string }
) {
  return apiPost<{ project_key: string; message: string; warnings?: string[] }>(`/project-templates/${templateId}/apply`, input);
}

export function saveAsTemplate(
  projectKey: string,
  input: { name: string; description?: string }
) {
  return apiPost<TemplateView>(`/projects/${key(projectKey)}/save-as-template`, input);
}
