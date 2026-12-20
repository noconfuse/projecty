<script lang="ts">
  // Notion 风格输入组合框:textarea 居中,已上传/上传中文件以卡片宫格展示在输入框顶部,
  // 底部 bottombar(粘性常驻)提供「添加文件」与右侧操作(默认提交按钮,可经 footer snippet 定制)。
  // 评论/描述正文编辑复用同一组件。
  import type { Snippet } from 'svelte';
  import { attachmentUrl } from '$lib/api/attachments';

  interface FileCard {
    id: string;
    name: string;
    size: number;
    url?: string | null;
    mime?: string | null;
  }
  interface UploadCard {
    key: string;
    name: string;
    size: number;
    uploadedBytes: number;
    error?: string | null;
    cancelled?: boolean;
  }

  let {
    value,
    onchange,
    placeholder = '输入内容…',
    ariaLabel = '输入内容',
    // 宿主用 <label> 包裹本组件时必须传入,经 label for 指向 textarea。
    // 否则附件卡片的删除按钮会成为 label 的第一个可标记后代,
    // 点卡片等非交互区会被浏览器转发成「点击第一张卡的删除按钮」。
    inputId,
    submitLabel = '提交',
    canSubmit = true,
    busy = false,
    rows = 3,
    files = [] as FileCard[],
    uploads = [] as UploadCard[],
    onFiles,
    onRemoveFile,
    onRemoveUpload,
    onSubmit,
    // 覆盖右侧按钮区(如描述场景的 取消/保存);缺省渲染提交按钮。
    footer,
    // 表单场景(创建/子任务弹窗):外观对齐全局 .field(常驻边框+沉底背景)。
    boxed = false
  }: {
    value: string;
    onchange: (value: string) => void;
    placeholder?: string;
    ariaLabel?: string;
    inputId?: string;
    submitLabel?: string;
    canSubmit?: boolean;
    busy?: boolean;
    rows?: number;
    files?: FileCard[];
    uploads?: UploadCard[];
    onFiles: (files: File[]) => void;
    onRemoveFile: (id: string) => void;
    onRemoveUpload: (key: string) => void;
    // 不传则底栏不渲染提交按钮(弹窗场景由弹窗自己的底部按钮提交)。
    onSubmit?: () => void;
    footer?: Snippet;
    boxed?: boolean;
  } = $props();

  let fileInput = $state<HTMLInputElement | null>(null);
  let inputEl = $state<HTMLTextAreaElement | null>(null);

  // textarea 随内容自动增高(height=内容高),由外层 .fc-scroll 限制显示高度并滚动。
  $effect(() => {
    void value;
    const el = inputEl;
    if (!el) return;
    el.style.height = 'auto';
    el.style.height = `${el.scrollHeight}px`;
  });

  const isImage = (mime?: string | null, name?: string) =>
    (mime ?? '').startsWith('image/') || /\.(png|jpe?g|gif|webp)$/i.test(name ?? '');
  // 预览地址两种来源:已上传附件是服务器相对路径(需拼 API 前缀);
  // 弹窗暂存是 URL.createObjectURL 的 blob: 地址,原样使用,拼前缀会裂图。
  const cardSrc = (url: string) => (/^(blob:|data:|https?:)/i.test(url) ? url : attachmentUrl(url));
  const extOf = (name: string) => {
    const ext = name.includes('.') ? (name.split('.').pop() ?? '') : '';
    return ext ? ext.slice(0, 4).toUpperCase() : 'FILE';
  };
  const bytes = (n: number) => {
    if (n < 1024) return `${n} B`;
    if (n < 1024 * 1024) return `${(n / 1024).toFixed(0)} KB`;
    return `${(n / (1024 * 1024)).toFixed(1)} MB`;
  };
  const percentOf = (u: UploadCard) =>
    u.size > 0 ? Math.min(100, Math.floor((u.uploadedBytes / u.size) * 100)) : 0;

  const hasCards = $derived(files.length > 0 || uploads.length > 0);

  function pickFiles(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const picked = Array.from(input.files ?? []);
    input.value = '';
    if (!picked.length) return;
    onFiles(picked);
  }

  // 粘贴截图/文件直接进上传通道(与「添加文件」同路);剪贴板只有文本时放行,
  // 不影响正文正常文字粘贴。宿主负责决定落到任务附件还是评论暂存区。
  function onPaste(event: ClipboardEvent) {
    const files = Array.from(event.clipboardData?.items ?? [])
      .filter((item) => item.kind === 'file')
      .map((item) => item.getAsFile())
      .filter((file): file is File => !!file);
    if (!files.length) return;
    event.preventDefault();
    onFiles(files);
  }
</script>

<div class="fc" class:boxed>
  <div class="fc-scroll">
    {#if hasCards}
      <div class="fc-top">
        {#each files as file (file.id)}
          <div class="fc-card">
            <span class="fc-thumb">
              {#if isImage(file.mime, file.name) && file.url}
                <img src={cardSrc(file.url)} alt={file.name} loading="lazy" />
              {:else}
                <span class="fc-ext">{extOf(file.name)}</span>
              {/if}
            </span>
            <span class="fc-info">
              <span class="fc-name" title={file.name}>{file.name}</span>
              <span class="fc-size">{bytes(file.size)}</span>
            </span>
            <button type="button" class="fc-remove" aria-label={`移除 ${file.name}`} onclick={() => onRemoveFile(file.id)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
            </button>
          </div>
        {/each}
        {#each uploads as up (up.key)}
          {@const percent = percentOf(up)}
          {@const failed = Boolean(up.error) || up.cancelled}
          <div class="fc-card" class:failed>
            <span class="fc-thumb"><span class="fc-ext" class:failed>{extOf(up.name)}</span></span>
            <span class="fc-info">
              <span class="fc-name" title={up.name}>{up.name}</span>
              {#if failed}
                <span class="fc-size error">{up.cancelled ? '已取消' : up.error}</span>
              {:else}
                <span class="fc-bar"><i style:width={`${percent}%`}></i></span>
                <span class="fc-size">{bytes(up.uploadedBytes)} / {bytes(up.size)}</span>
              {/if}
            </span>
            <button type="button" class="fc-remove" aria-label={`移除 ${up.name}`} onclick={() => onRemoveUpload(up.key)}>
              <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>
            </button>
          </div>
        {/each}
      </div>
    {/if}

    <textarea class="fc-input" id={inputId} bind:value={value} bind:this={inputEl} oninput={(e) => onchange((e.currentTarget as HTMLTextAreaElement).value)} onpaste={onPaste} {rows} {placeholder} aria-label={ariaLabel}></textarea>
  </div>

  <div class="fc-bottombar">
    <input type="file" multiple hidden bind:this={fileInput} onchange={pickFiles} />
    <span class="fc-spacer"></span>
    <button type="button" class="fc-add" disabled={busy} onclick={() => fileInput?.click()}>
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M12 5v14M5 12h14"/></svg>
      <span>添加文件</span>
    </button>
    {#if footer}
      {@render footer()}
    {:else if onSubmit}
      <button type="button" class="btn btn-primary btn-sm" disabled={!canSubmit || busy} onclick={onSubmit}>{submitLabel}</button>
    {/if}
  </div>
</div>

<style>
  .fc { display: flex; flex-direction: column; gap: 6px; min-width: 0; box-sizing: border-box; border: 1px solid transparent; border-radius: var(--radius-md); background: transparent; padding: 4px 8px; transition: border-color var(--transition-fast), box-shadow var(--transition-fast), background-color var(--transition-fast); }
  .fc:hover { background: var(--color-hover); border-color: var(--color-border-weak); }
  .fc:focus-within { background: var(--color-surface-sunken); border-color: var(--color-primary); box-shadow: var(--color-focus-ring); }

  /* boxed:表单场景对齐全局 .field —— 常驻边框 + 沉底背景,hover 深边框,focus 主色边框无光环 */
  .fc.boxed { border-color: var(--color-border); background: var(--color-surface-sunken); padding: 7px 10px; }
  .fc.boxed:hover { background: var(--color-surface-sunken); border-color: var(--color-border-strong); }
  .fc.boxed:focus-within { background: var(--color-surface-sunken); border-color: var(--color-primary); box-shadow: none; }
  .fc.boxed .fc-input { font-size: 13px; }

  /* 滚动内容区:卡片 + textarea 一并随内容增高,超限时容器滚动;bottombar 固定底部 */
  .fc-scroll { display: flex; flex-direction: column; gap: 6px; flex: 1 1 auto; min-height: 0; max-height: 260px; overflow-y: auto; }

  /* 顶部:文件卡片宫格,一行多个 */
  .fc-top {
    display: grid; grid-template-columns: repeat(auto-fill, minmax(180px, 1fr)); gap: 8px;
    flex: none;
  }
  .fc-card {
    position: relative; display: flex; align-items: center; gap: 8px;
    padding: 6px 8px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-sm);
    background: var(--color-surface-raised); min-width: 0;
  }
  .fc-card.failed { border-color: color-mix(in srgb, var(--color-danger) 55%, transparent); }
  .fc-thumb {
    flex: none; display: inline-flex; align-items: center; justify-content: center;
    width: 34px; height: 26px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-sm);
    background: var(--color-surface); overflow: hidden;
  }
  .fc-thumb img { width: 100%; height: 100%; object-fit: cover; }
  .fc-ext { font: 600 9px var(--font-mono); color: var(--color-primary-strong); letter-spacing: 0.04em; }
  .fc-ext.failed { color: var(--color-danger); }
  .fc-info { flex: 1; min-width: 0; display: grid; gap: 3px; }
  .fc-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-size: 12px; color: var(--color-text); }
  .fc-size { font-size: 11px; color: var(--color-text-muted); font-family: var(--font-mono); }
  .fc-size.error { color: var(--color-danger); font-family: var(--font-ui); }
  .fc-bar { display: block; height: 3px; border-radius: 2px; background: var(--color-border-weak); overflow: hidden; }
  .fc-bar i { display: block; height: 100%; background: var(--color-primary); transition: width 150ms ease; }
  .fc-remove {
    flex: none; display: inline-flex; align-items: center; justify-content: center;
    width: 20px; height: 20px; padding: 0; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); cursor: pointer;
  }
  .fc-remove:hover { background: var(--color-hover); color: var(--color-danger); }
  .fc-remove svg { width: 13px; height: 13px; }

  .fc-input {
    width: 100%; box-sizing: border-box; resize: none; min-height: 60px; padding: 0;
    border: 0; background: transparent; color: var(--color-text); font-size: 14px; line-height: 1.7; white-space: pre-wrap;
    flex: 1 1 auto;
  }
  .fc-input:focus { outline: none; box-shadow: none; }
  .fc-input::placeholder { color: var(--color-text-muted); }

  /* 底部:bottombar,无背景色,撑满容器,按钮靠右,图标与文字垂直对齐 */
  .fc-bottombar { display: flex; align-items: center; justify-content: flex-end; gap: 8px; flex: none; min-height: 30px; width: 100%; box-sizing: border-box; background: transparent; }
  .fc-spacer { flex: 1; }
  .fc-add {
    display: inline-flex; align-items: center; justify-content: center; gap: 5px;
    padding: 3px 8px; border: 0; border-radius: var(--radius-sm);
    background: transparent; color: var(--color-text-muted); font-size: 12.5px; cursor: pointer;
    line-height: 1;
  }
  .fc-add:hover:not(:disabled) { color: var(--color-text); background: transparent; }
  .fc-add:disabled { opacity: 0.55; cursor: not-allowed; }
  .fc-add svg { width: 13px; height: 13px; flex: none; display: block; }
  .fc-add span { line-height: 1; display: inline-flex; align-items: center; }
</style>
