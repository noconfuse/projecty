<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { goto } from '$app/navigation';
  import EmptyState from '$lib/components/EmptyState.svelte';
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { createProject } from '$lib/api/projects';
  import { listDepartments } from '$lib/api/departments';
  import { listTemplates, applyTemplate } from '$lib/api/templates';
  import { listChainTemplates, type ChainTemplate } from '$lib/api/task-chains';
  import type { DepartmentView, TemplateView } from '$lib/api/types';
  import { toast } from '$lib/features/ui/toast.svelte';

  let isOpen = $state(false);
  let projectKey = $state('');
  let name = $state('');
  let description = $state('');
  let departmentId = $state('');
  let selectedTemplateId = $state<string | ''>('');
  // ⚠️ 用户一旦手动改过 Key，就不再被「名称自动生成」覆盖（尊重用户输入）。
  let keyTouched = $state(false);

  let departments = $state<DepartmentView[]>([]);
  let templates = $state<TemplateView[]>([]);
  let chainTemplates = $state<ChainTemplate[]>([]);
  let submitting = $state(false);

  // 模板的 chains 只是「该行业推荐什么阶段链」的声明，apply 不自动实例化：
  // 建项目成功后跳任务页 ?guide=chain，由新手引导带用户试建一次（见 chain-guide.svelte.ts）。

  const selectedTemplate = $derived(templates.find(t => t.id === selectedTemplateId) ?? null);

  function chainName(key: string): string {
    return chainTemplates.find(t => t.key === key)?.name ?? key;
  }

  /** 模板卡 meta 行：状态/标签之外，骨架四件（字段/链/文档/里程碑）有才显示。 */
  function templateMeta(tpl: TemplateView): string {
    const c = tpl.config;
    const parts = [`${c.statuses.length} 状态`, `${c.labels.length} 标签`];
    if (c.custom_fields.length > 0) parts.push(`${c.custom_fields.length} 字段`);
    if ((c.chains?.length ?? 0) > 0) parts.push(`${c.chains!.length} 阶段链`);
    if ((c.initial_docs?.length ?? 0) > 0) parts.push(`${c.initial_docs!.length} 文档`);
    if ((c.milestones?.length ?? 0) > 0) parts.push(`${c.milestones!.length} 里程碑`);
    return parts.join(' · ');
  }

  async function open() {
    isOpen = true;
    // reset
    projectKey = ''; name = ''; description = ''; departmentId = '';
    selectedTemplateId = '';
    keyTouched = false;
    // 懒加载
    try {
      const [deptRes, tplRes, chainRes] = await Promise.all([
        listDepartments().catch(() => ({ data: { items: [] } })),
        listTemplates().catch(() => ({ data: [] })),
        listChainTemplates().catch(() => ({ data: [] })),
      ]);
      departments = deptRes.data.items;
      templates = tplRes.data;
      chainTemplates = chainRes.data;
    } catch { /* 静默 */ }
  }
  function close() { isOpen = false; }

  // —— 项目 Key 自动预填（docs/20 迭代里用户提的：让用户手填容易瞎写/重复）——
  // 名称 → 建议 Key：中文取拼音首字母、英文取首字母，拼成大写短标识。
  // ⚠️ pinyin-pro 比较重（~950KB），只在弹窗打开、真的需要转换时才动态加载，
  //    不拖首屏（与项目里 mermaid/markmap 同一个懒加载策略）。
  // ⚠️ 预填只是**建议**，用户可随意改（改过就不被覆盖）；后端仍做最终校验与唯一性。
  let keySuggestionTimer: ReturnType<typeof setTimeout> | null = null;

  async function applyKeySuggestion(raw: string) {
    if (keyTouched) return; // 用户手动改过 Key，尊重输入
    const trimmed = raw.trim();
    if (!trimmed) {
      projectKey = ''; // 名称清空时 Key 也跟着清
      return;
    }
    // 按「中英/符号边界」切段：每段单独取首字母，ASCII 段取首字符，中文段用 pinyin 首字母。
    // 这样「用户 Ops 中心」「跨境电商 2026」都能给出兼顾两段的建议。
    const segments = trimmed.match(/[A-Za-z0-9]+|[\u4e00-\u9fff]+/g);
    let firsts = '';

    const pinyin = await importPinyinForSuggestion();
    for (const seg of segments ?? []) {
      if (/[A-Za-z0-9]/.test(seg)) {
        firsts += seg[0]!.toUpperCase();
      } else if (pinyin) {
        const result = pinyin(seg, { pattern: 'first', toneType: 'none', type: 'array' }) as unknown as { join: (sep: string) => string } | string;
        firsts += (typeof result === 'string' ? result : result.join('')).toUpperCase();
      }
    }
    // 只留合法字符（大写字母/数字/短横线），后端 normalize 同样只收这些
    const cleaned = firsts.replace(/[^A-Z0-9-]/g, '');
    if (!cleaned) return;
    projectKey = cleaned.slice(0, 32);
  }

  let pinyinModulePromise: Promise<typeof import('pinyin-pro').pinyin | null> | null = null;
  /** 懒加载 pinyin-pro（~950KB，只在真有中文段时才动态拉，不拖首屏）。 */
  async function importPinyinForSuggestion(): Promise<typeof import('pinyin-pro').pinyin | null> {
    if (!pinyinModulePromise) {
      pinyinModulePromise = import('pinyin-pro')
        .then((m) => m.pinyin)
        .catch(() => null);
    }
    return pinyinModulePromise;
  }

  function onNameInput(value: string) {
    name = value;
    // 名称输入节流：停止前一个定时器，500ms 后触发建议，避免每个字符都去转拼音
    if (keySuggestionTimer) clearTimeout(keySuggestionTimer);
    keySuggestionTimer = setTimeout(() => void applyKeySuggestion(value), 500);
  }

  function onKeyInput(value: string) {
    projectKey = value;
    // 用户输入区域有实际内容（非仅我自动填的）才算「触碰」
    keyTouched = value.trim().length > 0;
  }

  function onOpenRequest() { open(); }

  // Esc 关闭已收口到 ModalSheet.svelte,这里只管「被谁打开」
  onMount(() => {
    window.addEventListener('create-project:open', onOpenRequest);
  });
  onDestroy(() => {
    window.removeEventListener('create-project:open', onOpenRequest);
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!projectKey.trim() || !name.trim()) {
      toast.error('项目 Key 和项目名称不能为空');
      return;
    }
    submitting = true;
    try {
      let key: string;
      let applyWarnings: string[] = [];
      if (selectedTemplateId) {
        const res = await applyTemplate(selectedTemplateId, {
          name: name.trim(), project_key: projectKey.trim(),
          description: description.trim() || undefined,
          primary_department_id: departmentId || undefined,
        });
        key = res.data.project_key;
        applyWarnings = res.data.warnings ?? [];
      } else {
        const res = await createProject({
          project_key: projectKey.trim(), name: name.trim(),
          description: description.trim() || undefined,
          primary_department_id: departmentId || undefined,
        });
        key = res.data.project_key;
      }
      toast.success(`项目 ${key} 创建成功`);
      // 骨架降级区（文档）失败不阻断建项目，但要让用户知道哪步没成
      if (applyWarnings.length > 0) {
        toast.info(`部分骨架未生成：${applyWarnings.join('；')}`, 8000);
      }
      // 模板带推荐阶段链：跳任务页并触发新手引导，带用户试建一次
      const guide = selectedTemplateId && (selectedTemplate?.config.chains?.length ?? 0) > 0 ? '?guide=chain' : '';
      close();
      await goto(`/projects/${key}/tasks${guide}`);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '项目创建失败');
    } finally {
      submitting = false;
    }
  }
</script>

<ModalSheet open={isOpen} title="新建项目" width={720} onClose={close} onSubmit={submit}>
  {#snippet body()}
    <div class="section">
      <div class="section-label">项目模板</div>
      <div class="template-picker">
        <label class="template-card {selectedTemplateId === '' ? 'active' : ''}">
          <input type="radio" bind:group={selectedTemplateId} value="" />
          <div class="template-body">
            <div class="template-name">不使用模板</div>
            <div class="template-meta">空白项目，手动配置状态和标签</div>
          </div>
        </label>
        {#each templates as tpl (tpl.id)}
          <label class="template-card {selectedTemplateId === tpl.id ? 'active' : ''}">
            <input type="radio" bind:group={selectedTemplateId} value={tpl.id} />
            <div class="template-body">
              <div class="template-name">
                {tpl.name}
                {#if tpl.is_builtin}<span class="builtin-badge">内置</span>{/if}
              </div>
              <div class="template-meta">{templateMeta(tpl)}</div>
            </div>
          </label>
        {/each}
        {#if templates.length === 0}<EmptyState title="暂无可用模板" size="sm" />{/if}
      </div>
      {#if selectedTemplate}
        <div class="template-preview">
          {#if selectedTemplate.config.statuses.length}
            <div class="preview-row"><span class="k">看板列</span>
              <div class="preview-chips">{#each selectedTemplate.config.statuses as s}<span class="chip {s.category}">{s.name}</span>{/each}</div>
            </div>
          {/if}
          {#if selectedTemplate.config.labels.length > 0}
            <div class="preview-row"><span class="k">标签</span>
              <div class="preview-chips">{#each selectedTemplate.config.labels as l}<span class="chip label">{l}</span>{/each}</div>
            </div>
          {/if}
          {#if selectedTemplate.config.custom_fields.length > 0}
            <div class="preview-row"><span class="k">字段</span>
              <div class="preview-chips">{#each selectedTemplate.config.custom_fields as f}<span class="chip field-chip">{f.field_name}</span>{/each}</div>
            </div>
          {/if}
          {#if (selectedTemplate.config.chains?.length ?? 0) > 0}
            <div class="preview-row"><span class="k">推荐阶段链</span>
              <div class="preview-chips">{#each selectedTemplate.config.chains ?? [] as c}<span class="chip chain-chip">{chainName(c.template_key)}</span>{/each}</div>
            </div>
          {/if}
          {#if (selectedTemplate.config.initial_docs?.length ?? 0) > 0}
            <div class="preview-row"><span class="k">文档</span>
              <div class="preview-chips">{#each selectedTemplate.config.initial_docs ?? [] as d}<span class="chip doc-chip">{d.title}</span>{/each}</div>
            </div>
          {/if}
          {#if (selectedTemplate.config.milestones?.length ?? 0) > 0}
            <div class="preview-row"><span class="k">里程碑</span>
              <div class="preview-chips">{#each selectedTemplate.config.milestones ?? [] as m}<span class="chip milestone-chip">{m}</span>{/each}</div>
            </div>
          {/if}
        </div>
      {/if}
    </div>

    <div class="section">
      <div class="section-label">基本信息</div>
      <div class="form-grid">
        <label><span>项目 Key</span><input class="field" value={projectKey} maxlength="32" placeholder="PROJ-OPS" oninput={(e) => onKeyInput((e.currentTarget as HTMLInputElement).value)} /></label>
        <label><span>项目名称</span><input class="field" value={name} placeholder="项目名称" oninput={(e) => onNameInput((e.currentTarget as HTMLInputElement).value)} /></label>
        <label class="full"><span>主责部门</span>
          <Dropdown
            value={departmentId}
            options={[
              { value: '', label: '暂不指定' },
              ...departments.map((department) => ({ value: department.id, label: `${department.name}（${department.code}）` }))
            ]}
            ariaLabel="主责部门"
            class="boxed"
            onselect={(value) => (departmentId = value)}
          />
        </label>
        <label class="full"><span>描述</span><textarea class="field" bind:value={description} rows="3" placeholder="项目目标与边界（可选）"></textarea></label>
      </div>
    </div>
  {/snippet}

  {#snippet foot()}
      <button class="btn btn-secondary" type="button" onclick={close}>取消</button>
      <button class="btn btn-primary" type="submit" disabled={submitting}>
        {submitting ? '创建中…' : (selectedTemplateId ? '从模板创建' : '创建项目')}
      </button>
  {/snippet}
</ModalSheet>

<style>
  /* 模态外壳(scrim / 卡片 / 标题栏 / 底栏)已收口到 ModalSheet.svelte */

  .section { display: grid; gap: 10px; }
  .section-label { font-size: 12px; font-weight: 500; letter-spacing: 0.04em; color: var(--color-text-muted); text-transform: uppercase; }

  .template-picker { display: grid; gap: 6px; }
  .template-card {
    display: grid; grid-template-columns: 16px 1fr; gap: 12px;
    padding: 10px 14px;
    border: 1px solid transparent;
    border-radius: var(--radius-md);
    cursor: pointer;
    transition: background-color var(--transition-fast), border-color var(--transition-fast);
  }
  .template-card:hover { background: var(--color-hover); }
  .template-card.active { background: var(--color-hover); border-color: var(--color-border-strong); }
  .template-card input[type="radio"] { align-self: center; margin-top: 0; accent-color: var(--color-primary); }
  .template-body { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .template-name { font-weight: 500; font-size: 13px; }
  .builtin-badge {
    font-size: 10px; padding: 1px 6px; border-radius: 999px;
    background: var(--color-primary-soft); color: var(--color-primary-strong); font-weight: 500;
  }
  .template-meta { font-size: 12px; color: var(--color-text-muted); margin-left: auto; }

  .template-preview { display: grid; gap: 6px; padding: 10px 14px; background: var(--color-surface-sunken); border-radius: var(--radius-md); }
  .preview-row { display: flex; align-items: center; gap: 10px; flex-wrap: wrap; }
  .preview-row .k { font-size: 11px; color: var(--color-text-muted); min-width: 36px; }
  .preview-chips { display: flex; flex-wrap: wrap; gap: 5px; }
  .chip { font-size: 11px; padding: 1px 7px; border-radius: 999px; background: var(--color-hover); border: 1px solid var(--color-border-weak); }
  .chip.todo { background: color-mix(in srgb, var(--color-warning) 15%, transparent); border-color: transparent; color: var(--color-warning); }
  .chip.active { background: var(--color-primary-soft); border-color: transparent; color: var(--color-primary-strong); }
  .chip.review { background: color-mix(in srgb, var(--color-warning) 20%, transparent); border-color: transparent; color: var(--color-warning); }
  .chip.done { background: color-mix(in srgb, var(--color-success) 12%, transparent); border-color: transparent; color: var(--color-success); }
  .chip.canceled { background: color-mix(in srgb, var(--color-danger) 12%, transparent); border-color: transparent; color: var(--color-danger); }
  .chip.label { background: color-mix(in srgb, #ec4899 14%, transparent); border-color: transparent; color: #be185d; }
  .chip.field-chip { background: color-mix(in srgb, #8b5cf6 14%, transparent); border-color: transparent; color: #6d28d9; }
  .chip.chain-chip { background: color-mix(in srgb, #0ea5e9 14%, transparent); border-color: transparent; color: #0369a1; }
  .chip.doc-chip { background: color-mix(in srgb, #f59e0b 14%, transparent); border-color: transparent; color: #b45309; }
  .chip.milestone-chip { background: color-mix(in srgb, #10b981 14%, transparent); border-color: transparent; color: #047857; }

  /* .form-grid 的窄屏折叠已随版式一起收口到 components.css(2026-10-01)。 */
</style>
