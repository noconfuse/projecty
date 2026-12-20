<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { toast } from '$lib/features/ui/toast.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import { ApiClientError } from '$lib/api/client';
  import {
    getProjectMatrixPolicy,
    applyProjectMatrixPolicy,
    type MatrixPolicy,
  } from '$lib/api/transition-rules';
  import { listStatuses } from '$lib/api/projects';
  import type { ProjectStatus } from '$lib/api/types';
  import { taskTypeOptions } from '$lib/features/task-types';

  // —— props ——
  let { projectId, projectKey, canEdit = false }: {
    projectId: string;
    projectKey: string;
    canEdit?: boolean;
  } = $props();

  // —— 共享:项目状态 category 列表 ——
  const DEFAULT_CATEGORIES: string[] = ['todo', 'active', 'review', 'done'];
  let categories = $state<string[]>([...DEFAULT_CATEGORIES]);
  let categoriesLoading = $state(true);

  onMount(async () => {
    try {
      const statuses = (await listStatuses(projectKey)).data as ProjectStatus[];
      const uniq = Array.from(new Set(statuses.map((s) => s.category).filter(Boolean)));
      if (uniq.length > 0) categories = uniq;
      // 建立「类别 → 该项目列名」映射：让用户看到的永远是自己的列，而非抽象类别
      // （一个类别多列时用「 / 」连接；某类别没有列则退化回类别中文名）。
      statusLabels = statuses.reduce<Record<string, string>>((acc, s) => {
        const prev = acc[s.category];
        acc[s.category] = prev ? `${prev} / ${s.name}` : s.name;
        return acc;
      }, {});
    } catch { /* fallback */ }
    categoriesLoading = false;
  });

  // ============================================================
  // 矩阵编辑器（唯一写入口：保存时后端全量重建物化规则）
  // ============================================================
  type MatrixRowKey = 'manager' | 'reviewer' | 'assignee' | 'member';

  const ROW_DEFS: { key: MatrixRowKey; label: string }[] = [
    { key: 'manager',  label: '负责人' },
    { key: 'reviewer', label: '评审人' },
    { key: 'assignee', label: '指派人' },
    { key: 'member',   label: '成员' },
  ];

  // category → 中文标签
  const CATEGORY_LABEL_ZH: Record<string, string> = {
    todo: '待办',
    active: '进行中',
    review: '评审中',
    done: '已完成',
  };
  // 类别 → 该项目列名组合（加载状态列表时填充）；有列名优先展示列名，避免用户面对抽象类别
  let statusLabels = $state<Record<string, string>>({});

  function catLabel(c: string) {
    return statusLabels[c] ?? CATEGORY_LABEL_ZH[c] ?? c;
  }

  // 默认矩阵: manager✅ / reviewer✅ / assignee除done✅ / member全关
  function buildDefaultMatrix(cats: string[]): Record<MatrixRowKey, Record<string, boolean>> {
    const m: Record<MatrixRowKey, Record<string, boolean>> = {
      manager: {}, reviewer: {}, assignee: {}, member: {},
    };
    for (const cat of cats) {
      m.manager[cat] = true;
      m.reviewer[cat] = true;
      m.assignee[cat] = cat !== 'done';
      m.member[cat] = false;
    }
    return m;
  }

  // 矩阵状态(初始快照即可:categories 加载完成后由 applyPolicy 重建,见 matrixLoaded 逻辑)
  let matrix = $state<Record<MatrixRowKey, Record<string, boolean>>>(untrack(() => buildDefaultMatrix(categories)));
  // 新建项目默认只让「交付型」任务过交接单门槛：功能/设计有交付物可验收，
  // 缺陷/回退/优化/重构/文档/维护不该被强制填单（与 m20261016_000084 的设计说明一致）。
  // 存量项目一律由 applyPolicyToMatrix 回填真实值，这里的初值不影响它们。
  const DEFAULT_HANDOVER_TYPES = ['feature', 'design'];
  // 交接单开关：进出「评审中」是否需要交接单（默认开，沿用历史行为）
  let requireHandover = $state(true);
  /** 交接单门槛适用类型：allTypes=true 表示全部类型（传 null） */
  let handoverAllTypes = $state(false);
  let handoverTypes = $state<string[]>([...DEFAULT_HANDOVER_TYPES]);
  // 子任务门槛开关：主任务进「评审中」是否要求子任务全部完成（默认开=必须全完成；勾选此项=允许豁免）
  let allowIncompleteSubtasks = $state(false);
  let matrixLoading = $state(false);
  let matrixSaving = $state(false);
  let matrixError = $state('');

  // 切换某一格
  function toggleCell(rowKey: MatrixRowKey, cat: string) {
    if (!canEdit) return;
    matrix[rowKey][cat] = !matrix[rowKey][cat];
    matrix = { ...matrix }; // 触发更新
  }

  // 加载后端矩阵策略
  async function loadMatrix() {
    matrixLoading = true;
    matrixError = '';
    try {
      const policy = (await getProjectMatrixPolicy(projectId)).data;
      applyPolicyToMatrix(policy);
    } catch (e) {
      // 404 说明后端还没存过 → 用默认值 (已经在 buildDefaultMatrix 里了)
      const msg = e instanceof ApiClientError ? e.message : (e instanceof Error ? e.message : '');
      if (msg && !msg.includes('404')) {
        matrixError = `加载失败: ${msg}`;
      }
    } finally {
      matrixLoading = false;
    }
  }

  // 把 MatrixPolicy 映射回 matrix
  function applyPolicyToMatrix(policy: MatrixPolicy) {
    const fresh = buildDefaultMatrix(categories);

    // 角色映射
    const roleMap: Record<string, MatrixRowKey> = { manager: 'manager', member: 'member' };
    for (const [role, catsOrStar] of Object.entries(policy.role_to_categories)) {
      const rowKey = roleMap[role];
      if (!rowKey) continue;
      fresh[rowKey] = {};
      for (const cat of categories) fresh[rowKey][cat] = false;
      if (catsOrStar.includes('*')) {
        for (const cat of categories) fresh[rowKey][cat] = true;
      } else {
        for (const cat of catsOrStar) {
          if (cat in fresh[rowKey]) fresh[rowKey][cat] = true;
        }
      }
    }

    // 关系映射
    const relMap: Record<string, MatrixRowKey> = { reviewer: 'reviewer', assignee: 'assignee' };
    for (const [rel, catsOrStar] of Object.entries(policy.relation_to_categories)) {
      const rowKey = relMap[rel];
      if (!rowKey) continue;
      fresh[rowKey] = {};
      for (const cat of categories) fresh[rowKey][cat] = false;
      if (catsOrStar.includes('*')) {
        for (const cat of categories) fresh[rowKey][cat] = true;
      } else {
        for (const cat of catsOrStar) {
          if (cat in fresh[rowKey]) fresh[rowKey][cat] = true;
        }
      }
    }

    matrix = fresh;
    requireHandover = policy.require_handover_on_review;
    const ht = policy.handover_task_types;
    handoverAllTypes = !ht || ht.length === 0;
    handoverTypes = handoverAllTypes ? [] : (ht ?? []);
    allowIncompleteSubtasks = policy.allow_incomplete_subtasks ?? false;
  }

  // 把 matrix 转成 MatrixPolicy 保存
  function buildPolicyFromMatrix(): MatrixPolicy {
    const role_to_categories: Record<string, string[]> = {};
    const relation_to_categories: Record<string, string[]> = {};

    for (const row of ROW_DEFS) {
      const rowData = matrix[row.key];
      const checked = Object.entries(rowData).filter(([, v]) => v).map(([k]) => k);
      // manager/member 是 project_role, reviewer/assignee 是 task_relation
      if (row.key === 'manager' || row.key === 'member') {
        role_to_categories[row.key] = checked;
      } else {
        relation_to_categories[row.key] = checked;
      }
    }

    return {
      role_to_categories,
      relation_to_categories,
      require_handover_on_review: requireHandover,
			handover_task_types: handoverAllTypes ? null : handoverTypes,
			allow_incomplete_subtasks: allowIncompleteSubtasks,
    };
  }

  async function saveMatrix() {
    if (!canEdit) return;
    matrixSaving = true;
    matrixError = '';
    try {
      await applyProjectMatrixPolicy(projectId, buildPolicyFromMatrix());
      toast.success('策略已保存');
    } catch (e) {
      // 操作类失败只弹 toast：不能把 matrixError 置上，否则面板被错误块整个吞掉（用户编辑内容消失）
      toast.error(e instanceof ApiClientError ? e.message : '保存失败');
    } finally {
      matrixSaving = false;
    }
  }

  function toggleHandoverType(value: string) {
    if (handoverTypes.includes(value)) {
      handoverTypes = handoverTypes.filter((t) => t !== value);
    } else {
      handoverTypes = [...handoverTypes, value];
    }
  }

  function toggleHandoverAllTypes() {
    handoverAllTypes = !handoverAllTypes;
    // 取消「全部」时默认勾上功能，避免出现「开关开着但任何类型都不命中」的死状态
    if (!handoverAllTypes && handoverTypes.length === 0) handoverTypes = [...DEFAULT_HANDOVER_TYPES];
  }

  // categories 加载完成后拉一次策略
  let matrixLoaded = $state(false);
  $effect(() => {
    if (!matrixLoaded && !categoriesLoading) {
      matrixLoaded = true;
      loadMatrix();
    }
  });
</script>

<section class="workspace-card transition-rules">
  <div class="card-head">
    <h2>状态流转</h2>
    {#if canEdit}
      <button
        class="btn btn-primary btn-sm"
        type="button"
        onclick={saveMatrix}
        disabled={matrixSaving || categoriesLoading || matrixLoading || !!matrixError}
      >
        <Icon name="save" size={14} />
        {matrixSaving ? '保存中…' : '保存策略'}
      </button>
    {:else}
      <span class="readonly-hint">只读 · 需要负责人权限才能修改</span>
    {/if}
  </div>

  {#if categoriesLoading}
    <LoadingState label="正在加载状态…" minHeight={160} />
  {:else if matrixLoading}
    <LoadingState label="正在加载策略…" minHeight={160} />
  {:else if matrixError}
    <div class="error-box">
      <span>{matrixError}</span>
      <button class="btn btn-sm btn-outline" type="button" onclick={() => void loadMatrix()}>重试</button>
    </div>
  {:else}
    <p class="sub">勾选各角色能把任务<strong>流转到</strong>哪些状态。行 = 角色/关系，列 = 目标状态。</p>

    <div class="matrix-wrap">
      <div class="matrix-grid" style="grid-template-columns: 90px repeat({categories.length}, 1fr);">
        <div class="matrix-corner" aria-hidden="true">
          <span class="hint-sm">→ 流转到</span>
        </div>
        {#each categories as cat (cat)}
          <div class="matrix-head" title={cat}>{catLabel(cat)}</div>
        {/each}

        {#each ROW_DEFS as row (row.key)}
          <div class="matrix-row-label">
            <span class="row-name">{row.label}</span>
          </div>
          {#each categories as cat (`${row.key}-${cat}`)}
            {@const checked = matrix[row.key][cat]}
            <button
              type="button"
              class="matrix-cell"
              class:checked={checked}
              class:disabled={!canEdit}
              disabled={!canEdit}
              onclick={() => toggleCell(row.key, cat)}
              aria-label={`${row.label} → ${catLabel(cat)} ${checked ? '允许' : '禁止'}`}
              role="switch"
              aria-checked={checked}
            >
              {#if checked}<span class="check"><Icon name="check" size={13} /></span>{:else}<span class="dash">—</span>{/if}
            </button>
          {/each}
        {/each}
      </div>
    </div>

    <div class="extra-switches">
      <label class="switch-row" class:disabled={!canEdit}>
        <input
          type="checkbox"
          bind:checked={requireHandover}
          disabled={!canEdit}
          role="switch"
          aria-label="进出评审中需要交接单"
        />
        <span class="switch-text">
          <span class="switch-label">进出「{catLabel('review')}」需要交接单</span>
        </span>
      </label>
      {#if requireHandover}
        <div class="handover-types" class:disabled={!canEdit}>
          <span class="hint-sm">适用类型：</span>
          <label class="type-chip" class:checked={handoverAllTypes}>
            <input
              type="checkbox"
              checked={handoverAllTypes}
              onchange={toggleHandoverAllTypes}
              disabled={!canEdit}
            />
            全部
          </label>
          {#each taskTypeOptions as opt (opt.value)}
            <label class="type-chip" class:checked={handoverAllTypes || handoverTypes.includes(opt.value)}>
              <input
                type="checkbox"
                checked={handoverAllTypes || handoverTypes.includes(opt.value)}
                onchange={() => toggleHandoverType(opt.value)}
                disabled={!canEdit || handoverAllTypes}
              />
              {opt.label}
            </label>
          {/each}
        </div>
      {/if}
      <label class="switch-row" class:disabled={!canEdit}>
        <input
          type="checkbox"
          bind:checked={allowIncompleteSubtasks}
          disabled={!canEdit}
          role="switch"
          aria-label="允许子任务未完成时进评审中"
        />
        <span class="switch-text">
          <span class="switch-label">允许子任务未完成时进「{catLabel('review')}」</span>
        </span>
      </label>
    </div>

  {/if}
</section>

<style>
  .transition-rules .card-head {
    display: flex; align-items: center; justify-content: space-between; gap: 12px;
    margin-bottom: 10px;
  }
  .transition-rules .card-head h2 { margin: 0; font-size: 14px; font-weight: 500; }
  .sub { margin: 0; color: var(--color-text-muted); font-size: 13px; }

  .error-box {
    padding: 12px 14px; border-radius: var(--radius-md);
    background: color-mix(in srgb, var(--color-danger) 12%, transparent);
    color: var(--color-danger); font-size: 13px;
    display: flex; align-items: center; justify-content: space-between; gap: 12px;
  }

  /* —— 矩阵 —— */
  .matrix-wrap { margin-top: 8px; }
  .matrix-grid {
    display: grid;
    gap: 3px;
  }
  .matrix-corner {
    display: flex; align-items: center; justify-content: flex-start;
    font-size: 11px; color: var(--color-text-muted);
  }
  .hint-sm { font-size: 11px; color: var(--color-text-muted); }
  .matrix-head {
    text-align: center; font-size: 12px; font-weight: 500;
    color: var(--color-text-secondary);
    padding: 3px 2px;
  }
  .matrix-row-label {
    display: flex; align-items: center;
    padding: 2px 6px;
  }
  .row-name { font-size: 12px; color: var(--color-text-secondary); }
  .matrix-cell {
    height: 28px; width: 100%;
    border: 1px solid var(--color-border);
    border-radius: var(--radius-sm);
    background: transparent;
    color: var(--color-text-muted);
    font-size: 14px;
    cursor: pointer;
    display: inline-flex; align-items: center; justify-content: center;
    transition: border-color var(--transition-fast), color var(--transition-fast), background var(--transition-fast);
  }
  .matrix-cell:hover:not(:disabled) {
    border-color: var(--color-primary);
    color: var(--color-primary);
  }
  .matrix-cell.checked {
    background: color-mix(in srgb, var(--color-success) 10%, transparent);
    border-color: color-mix(in srgb, var(--color-success) 40%, transparent);
    color: var(--color-success);
  }
  .matrix-cell .check { font-size: 14px; font-weight: 600; line-height: 1; }
  .matrix-cell .dash { color: var(--color-text-weak); font-size: 13px; line-height: 1; }
  .matrix-cell.checked .dash { display: none; }
  .matrix-cell.disabled { cursor: not-allowed; opacity: 0.5; }

  /* —— 附加开关（交接单 / 子任务门槛） —— */
  .extra-switches { margin-top: 12px; padding-top: 12px; border-top: 1px dashed var(--color-border-weak); display: grid; gap: 10px; }
  .switch-row { display: flex; align-items: flex-start; gap: 10px; cursor: pointer; }
  .switch-row.disabled { cursor: not-allowed; opacity: 0.6; }
  .switch-row input[type="checkbox"] { margin-top: 2px; width: 15px; height: 15px; accent-color: var(--color-primary); flex-shrink: 0; }
  .switch-text { display: grid; gap: 2px; }
  .switch-label { font-size: 13px; font-weight: 500; color: var(--color-text); }
  .handover-types {
    display: flex; align-items: center; flex-wrap: wrap; gap: 6px;
    margin-left: 25px;
  }
  .handover-types.disabled { opacity: 0.6; }
  .handover-types .hint-sm { color: var(--color-text-muted); font-size: 12px; }
  .type-chip {
    display: inline-flex; align-items: center; gap: 4px;
    padding: 2px 10px; border-radius: 999px; font-size: 12px; cursor: pointer;
    border: 1px solid var(--color-border-weak); color: var(--color-text-muted);
    background: transparent;
  }
  .type-chip.checked {
    border-color: var(--color-primary); color: var(--color-primary);
    background: color-mix(in srgb, var(--color-primary) 8%, transparent);
  }
  .type-chip input[type="checkbox"] { display: none; }
  .readonly-hint { margin: 0; font-size: 12px; color: var(--color-text-muted); }
</style>
