import { apiGet } from './client';
import type { Overview, ProjectSummary, PeriodSummary, ProjectEfficiency, OverviewEfficiency } from './types';

const key = (value: string) => encodeURIComponent(value);

export function getOverview() {
  return apiGet<Overview>('/stats/overview');
}

export function getOverviewEfficiency() {
  return apiGet<OverviewEfficiency>('/stats/overview/efficiency');
}

export function getProjectSummary(projectKey: string) {
  return apiGet<ProjectSummary>(`/stats/project/${key(projectKey)}/summary`);
}

export function getProjectEfficiency(projectKey: string) {
  return apiGet<ProjectEfficiency>(`/stats/project/${key(projectKey)}/efficiency`);
}

export function getPeriodSummary(projectKey: string, periodId: string) {
  return apiGet<PeriodSummary>(`/stats/project/${key(projectKey)}/period/${periodId}/summary`);
}
