import { apiGet, apiPost } from './client';
import type { FieldDefinitionView, TaskFieldValueView } from './types';

const key = (value: string) => encodeURIComponent(value);

// —— 项目级：字段定义 CRUD ——
export function listProjectFields(projectKey: string) {
  return apiGet<FieldDefinitionView[]>(`/projects/${key(projectKey)}/custom-fields`);
}

export function createProjectField(
  projectKey: string,
  input: { field_key: string; field_name: string; field_type: string; options?: unknown; default_value?: unknown; is_required?: boolean; sort_order?: number }
) {
  return apiPost<FieldDefinitionView>(`/projects/${key(projectKey)}/custom-fields`, input);
}

export function deleteProjectField(projectKey: string, fieldId: string) {
  return apiPost<{ message: string }>(`/projects/${key(projectKey)}/custom-fields/${key(fieldId)}`, { deleted: true });
}

// —— 任务级：值读写 ——
export function listTaskCustomValues(taskKey: string) {
  return apiGet<TaskFieldValueView[]>(`/tasks/${key(taskKey)}/custom-fields`);
}

export function upsertTaskCustomValues(
  taskKey: string,
  values: Record<string, unknown>
) {
  return apiPost<TaskFieldValueView[]>(`/tasks/${key(taskKey)}/custom-fields`, { values });
}
