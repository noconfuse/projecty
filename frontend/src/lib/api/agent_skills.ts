import { apiGet } from './client';
import type { AgentSkill } from './types';

// Agent 角色技能包 (docs/17 §3.1): 后端嵌入 mcp-adapter/skills 原文下发, 与 MCP prompts 同一事实源。
export function listAgentSkills() { return apiGet<AgentSkill[]>('/agent-skills'); }
