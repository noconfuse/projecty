<script lang="ts">
  // 任务页四视图（列表/看板/时间线/日历）共享的页头：导入/导出两件项目级工具收口到这里。
  // 回收站入口 2026-10-20 移除：恢复/彻底删除统一走独立 /recycle-bin 页（侧栏「系统」组）。
  // 「新建任务」的模态仍由各视图自己持有，这里只留按钮 + oncreate 回调 ——
  // 本仓没有用过 $bindable，不为一个按钮引入新范式。
  import type { Snippet } from 'svelte';
  import Modal from '$lib/components/Modal.svelte';
  import Icon from '$lib/components/icons/Icon.svelte';
  import TaskStats from './TaskStats.svelte';
  import { ApiClientError } from '$lib/api/client';
  import { downloadTaskExport, importTasks } from '$lib/api/tasks';
  import type { TaskFilters } from '$lib/api/tasks';
  import type { ImportResult } from '$lib/api/types';
  import type { TaskStats as TaskStatsData } from '$lib/features/task-stats';
  import { toast } from '$lib/features/ui/toast.svelte';

  interface Props {
    projectKey: string;
    stats: TaskStatsData;
    /** 视图切换分段控件，由 tasks 外壳提供，渲染在页头 meta 行首位。 */
    viewSwitch: Snippet;
    /** 打开「新建任务」模态（模态由各视图自己持有）。 */
    oncreate: () => void;
    /** 导出时带上的筛选条件；看板/时间线/日历没有筛选栏，不传即导出项目全部任务。 */
    exportFilters?: TaskFilters;
    /** 导入成功后调用，让当前视图重载自己的数据。 */
    onchanged?: () => void;
  }

  let { projectKey, stats, viewSwitch, oncreate, exportFilters, onchanged }: Props = $props();

  // —— 导出 ——
  let exporting = $state(false);

  async function exportCsv() {
    exporting = true;
    try {
      const blob = await downloadTaskExport(projectKey, exportFilters);
      const url = URL.createObjectURL(blob);
      const anchor = document.createElement('a');
      anchor.href = url;
      anchor.download = `${projectKey}-tasks.csv`;
      anchor.click();
      URL.revokeObjectURL(url);
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '导出失败');
    } finally {
      exporting = false;
    }
  }

  // —— 导入 ——
  // 定位：首次把别的系统的任务搬进来。只新建，不覆盖；模板、预览、确认三步。
  // 不猜外部系统的列名 —— 用户按我们的模板填，表里只认下面这套表头。
  const TEMPLATE_HEADER = 'task_key,title,status,priority,assignee,reviewer,task_type,milestone,labels,start_at,due_at,description';
  const TEMPLATE_CSV = [
    TEMPLATE_HEADER,
    ',示例任务（导入前请删除本行）,待办,high,,,feature,,标签A|标签B,2026-12-01,2026-12-10,按模板填写后删掉本行'
  ].join('\n') + '\n';

  let importOpen = $state(false);
  let importCsv = $state('');
  let importFileName = $state('');
  let importRowCount = $state(0);
  let importHeader = $state('');
  let importLoading = $state(false);
  let importResult = $state<ImportResult | null>(null);
  let dragging = $state(false);
  let fileInput = $state<HTMLInputElement | null>(null);

  function downloadTemplate() {
    // BOM 让 Excel / WPS 直接双击打开不乱码；读入时 readFile 会把它去掉。
    const blob = new Blob(['\uFEFF', TEMPLATE_CSV], { type: 'text/csv;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = `${projectKey}-任务导入模板.csv`;
    anchor.click();
    URL.revokeObjectURL(url);
  }

  function clearImport() {
    if (importLoading) return;
    importCsv = '';
    importFileName = '';
    importRowCount = 0;
    importHeader = '';
    importResult = null;
    if (fileInput) fileInput.value = '';
  }

  async function readFile(file: File) {
    if (!file.name.toLowerCase().endsWith('.csv')) {
      toast.error('只收 .csv 文件，请按模板另存为 CSV');
      return;
    }
    let text = await file.text();
    text = text.replace(/^\uFEFF/, '').replace(/\r\n?/g, '\n');
    const lines = text.split('\n');
    importCsv = text;
    importFileName = file.name;
    importHeader = lines[0] ?? '';
    importRowCount = lines.filter((line) => line.trim()).length - 1;
    importResult = null;
  }

  function onFilePicked(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const picked = input.files?.[0] ?? null;
    input.value = ''; // 同一个文件再选一次也要触发 change
    if (picked) void readFile(picked);
  }

  function pickFile() {
    fileInput?.click();
  }

  function onDragOver(event: DragEvent) {
    event.preventDefault();
    dragging = true;
  }

  function onDragLeave(event: DragEvent) {
    event.preventDefault();
    dragging = false;
  }

  function onDrop(event: DragEvent) {
    event.preventDefault();
    dragging = false;
    const picked = event.dataTransfer?.files?.[0];
    if (picked) void readFile(picked);
  }

  async function runImport(dryRun: boolean) {
    importLoading = true;
    try {
      importResult = (await importTasks(projectKey, importCsv, dryRun)).data;
    } catch (error) {
      toast.error(error instanceof ApiClientError ? error.message : '导入失败');
    } finally {
      importLoading = false;
    }
  }

  async function confirmImport() {
    await runImport(false);
    if (importResult && !importResult.dry_run && importResult.created > 0) {
      onchanged?.();
    }
  }

  function closeImport() {
    if (importLoading) return;
    importOpen = false;
    clearImport();
  }
</script>

<header class="page-head">
  <div class="meta-row">
    {@render viewSwitch()}
    <TaskStats {stats} />
  </div>
  <div class="header-actions">
    <button class="btn btn-muted btn-sm" type="button" onclick={() => (importOpen = true)} title="导入 CSV">
      <Icon name="upload" size={15} />
    </button>
    <button class="btn btn-muted btn-sm" type="button" onclick={exportCsv} disabled={exporting} title="导出 CSV">
      <Icon name="download" size={15} />
    </button>
    <button class="btn btn-primary btn-sm" type="button" onclick={oncreate}>＋ 新建任务</button>
  </div>
</header>

<Modal open={importOpen} title="导入 CSV 任务" width={720} onClose={closeImport}>
  <p class="import-hint">按模板填好 CSV 再上传。<strong>只新建，不覆盖已有任务。</strong></p>

  <div class="import-toolbar">
    <button class="btn btn-secondary btn-sm" type="button" onclick={downloadTemplate}>下载模板</button>
    <span class="import-toolbar-note">首行是表头，<code>title</code> 必填</span>
  </div>

  <div
    class="import-drop"
    class:dragging
    class:filled={!!importFileName}
    role="group"
    aria-label="导入文件"
    ondragover={onDragOver}
    ondragleave={onDragLeave}
    ondrop={onDrop}
  >
    <input type="file" accept=".csv,text/csv" hidden bind:this={fileInput} onchange={onFilePicked} />
    {#if importFileName}
      <div class="file-row">
        <Icon name="doc" size={16} />
        <span class="file-name">{importFileName}</span>
        <span class="file-meta">{importRowCount} 行</span>
        <button class="btn btn-muted btn-sm" type="button" onclick={pickFile} disabled={importLoading}>换一份</button>
        <button class="btn btn-muted btn-sm" type="button" onclick={clearImport} disabled={importLoading}>移除</button>
      </div>
      <div class="file-header">表头 · {importHeader.replaceAll(',', ', ')}</div>
    {:else}
      <Icon name="upload" size={20} />
      <button class="btn btn-secondary btn-sm" type="button" onclick={pickFile}>选择 CSV 文件</button>
      <span class="drop-tip">或把文件拖到这里</span>
    {/if}
  </div>

  <details class="import-cols">
    <summary>列名与填写规则</summary>
    <p><code>{TEMPLATE_HEADER}</code></p>
    <p>只有 <code>title</code> 必填，其余留空。<code>labels</code> 用 <code>|</code> 分隔，日期写 <code>2026-12-01</code>，描述含逗号时用双引号包住整段。状态名不存在会自动新建一列。模板里的示例行请先删掉。</p>
  </details>

  <div class="import-actions">
    <button class="btn btn-secondary" type="button" onclick={() => runImport(true)} disabled={importLoading || !importCsv.trim()}>
      {importLoading ? '处理中…' : '预览'}
    </button>
    <button class="btn btn-muted" type="button" onclick={clearImport} disabled={importLoading}>清空</button>
  </div>

  {#if importResult}
    <div class="import-result">
      <div class="import-summary">
        {#if importResult.dry_run}
          <strong class="result-title"><Icon name="doc" size={14} /> 预览</strong>
          <span>{importResult.total} 行</span>
          <span class="tag-green">将创建 {importResult.rows.filter((r) => r.ok).length}</span>
          {#if importResult.skipped}<span class="tag-gray">跳过 {importResult.skipped}</span>{/if}
        {:else}
          <strong class="result-title"><Icon name="check" size={14} /> 已导入</strong>
          <span>{importResult.total} 行</span>
          {#if importResult.created}<span class="tag-green">创建 {importResult.created}</span>{/if}
          {#if importResult.skipped}<span class="tag-gray">跳过 {importResult.skipped}</span>{/if}
        {/if}
      </div>
      <div class="import-table-wrap">
        <table class="import-table">
          <thead>
            <tr><th>行</th><th>Task Key</th><th>动作</th><th>状态</th><th>备注</th></tr>
          </thead>
          <tbody>
            {#each importResult.rows as row (row.line)}
              <tr>
                <td>{row.line}</td>
                <td><code>{row.task_key}</code></td>
                <td>
                  {#if row.action === 'create'}<span class="tag-green">create</span>
                  {:else}<span class="tag-gray">skip</span>
                  {/if}
                </td>
                <td>{#if row.ok}<Icon name="check" size={15} />{:else}<Icon name="x" size={15} />{/if}</td>
                <td>{row.error ?? '-'}</td>
              </tr>
            {/each}
          </tbody>
        </table>
      </div>
      {#if importResult.dry_run && importResult.rows.some((r) => r.ok)}
        <button class="btn btn-primary" type="button" onclick={confirmImport} disabled={importLoading}>
          {importLoading ? '提交中…' : `确认导入 ${importResult.rows.filter((r) => r.ok).length} 行`}
        </button>
      {/if}
    </div>
  {/if}
</Modal>

<style>
  p { margin: 0; }

  .import-hint { margin: 0 0 10px; color: var(--color-text-muted); font-size: 12px; line-height: 1.6; }
  .import-toolbar-note code, .import-cols code { padding: 1px 5px; border-radius: 3px; background: var(--color-surface-sunken); color: var(--color-primary-strong); font-size: 11px; font-family: var(--font-mono); }

  .import-toolbar { display: flex; align-items: center; gap: 10px; margin-bottom: 10px; }
  .import-toolbar-note { color: var(--color-text-muted); font-size: 12px; }

  .import-drop {
    display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px;
    min-height: 112px; padding: 14px; border: 1px dashed var(--color-border-weak);
    border-radius: var(--radius-md); background: var(--color-surface-sunken);
  }
  .import-drop.dragging { border-color: var(--color-primary-strong); }
  .import-drop.filled { align-items: stretch; justify-content: flex-start; gap: 6px; min-height: 0; }
  .drop-tip { color: var(--color-text-muted); font-size: 12px; }
  .file-row { display: flex; align-items: center; gap: 8px; font-size: 13px; }
  .file-name { font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-meta { color: var(--color-text-muted); font-size: 12px; white-space: nowrap; }
  .file-row .btn:first-of-type { margin-left: auto; }
  .file-header { color: var(--color-text-muted); font-size: 11px; font-family: var(--font-mono); line-height: 1.6; word-break: break-all; }

  .import-cols { margin: 10px 0 0; color: var(--color-text-muted); font-size: 12px; line-height: 1.6; }
  .import-cols summary { width: fit-content; cursor: pointer; }
  .import-cols summary:hover { color: var(--color-primary-strong); }
  .import-cols p { margin: 8px 0 0; }
  .import-actions { display: flex; gap: 8px; margin-top: 12px; }

  .import-result { margin-top: 14px; display: grid; gap: 12px; }
  .import-summary { display: flex; flex-wrap: wrap; gap: 8px; align-items: center; font-size: 13px; }
  .import-summary strong { color: var(--color-text); }
  .result-title { display: inline-flex; align-items: center; gap: 4px; }
  .tag-green, .tag-gray { padding: 2px 8px; border-radius: 999px; font-size: 11px; font-weight: 500; }
  .tag-green { color: var(--color-success); background: color-mix(in srgb, var(--color-success) 14%, transparent); }
  .tag-gray { color: var(--color-text-muted); background: var(--color-surface-sunken); }

  .import-table-wrap { max-height: 240px; overflow: auto; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); }
  .import-table { width: 100%; border-collapse: collapse; font-size: 12px; }
  .import-table th, .import-table td { padding: 7px 10px; text-align: left; border-bottom: 1px solid var(--color-border-weak); white-space: nowrap; }
  .import-table th { position: sticky; top: 0; background: var(--color-surface-sunken); color: var(--color-text-muted); font-weight: 600; }
  .import-table th:last-child, .import-table td:last-child { white-space: normal; min-width: 220px; }
  .import-table code { color: var(--color-primary-strong); font-family: var(--font-mono); }
</style>
