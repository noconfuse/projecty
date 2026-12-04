<script lang="ts" module>
  import type { Attachment } from '$lib/api/types';
  import { formatBytes } from '$lib/format';

  export type PreviewKind = 'image' | 'pdf' | 'markdown' | 'html' | 'docx' | 'xlsx' | 'csv' | 'audio' | 'video' | 'text';

  // 文本类预览的最大字节数:超出走原有下载/新窗口逻辑,避免一次性拉超长文本卡顿。
  const TEXT_PREVIEW_MAX_BYTES = 2 * 1024 * 1024;

  const TEXT_EXTS = ['txt', 'log', 'json', 'xml', 'yaml', 'yml', 'ini', 'conf', 'sql', 'sh', 'py', 'js', 'ts', 'css', 'rs', 'go', 'java', 'c', 'cpp', 'h'];

  export const previewKindOf = (item: Attachment): PreviewKind | null => {
    const mime = (item.mime_type || '').toLowerCase();
    if (mime.startsWith('image/')) return 'image';
    // 图片后缀在 kwargs 未识别时兜底:还未到嗅探定型,先按扩展名猜
    const ext = item.file_name.includes('.') ? (item.file_name.split('.').pop() ?? '').toLowerCase() : '';
    if (ext === 'pdf') return 'pdf';
    if (ext === 'docx') return 'docx';
    if (ext === 'xlsx') return 'xlsx';
    if (ext === 'csv' || ext === 'tsv') return 'csv';
    if (ext === 'md' || ext === 'markdown' || ext === 'mdown') return 'markdown';
    if (ext === 'html' || ext === 'htm' || ext === 'xhtml') return 'html';
    if (['mp3', 'wav', 'ogg', 'oga', 'm4a', 'aac', 'flac', 'opus', 'weba'].includes(ext)) return 'audio';
    if (['mp4', 'm4v', 'webm', 'ogv', 'mov', 'mkv'].includes(ext)) return 'video';
    if (TEXT_EXTS.includes(ext)) return 'text';
    return null;
  };

  export const canPreviewAttachment = (item: Attachment): boolean => {
    const kind = previewKindOf(item);
    if (kind === 'image' || kind === 'pdf' || kind === 'audio' || kind === 'video') return true;
    return kind !== null && item.byte_size <= TEXT_PREVIEW_MAX_BYTES;
  };
</script>

<script lang="ts">
  // 附件预览大模态:毛玻璃遮罩 + 大尺寸卡片,按类型渲染图片/Markdown/HTML/PDF/Office/音视频。
  // ⚠️ 任务附件接口对非图片发 `Content-Disposition: attachment`(防 HTML/SVG 同源脚本),
  //    所以不能直接把 URL 塞进 <iframe>/<img> —— 那会触发下载。统一 fetch 拿字节再渲染:
  //      · image / pdf            → blob URL(blob URL 不带 disposition,浏览器内置渲染)
  //      · audio / video          → 直连 URL 播放(媒体标签不受 attachment 约束,边下边播)
  //      · html                   → 文本进 sandbox="" iframe(无脚本)
  //      · docx                   → mammoth 转 HTML → DOMPurify
  //      · xlsx / csv             → 解析成表格
  //      · markdown / text        → marked + DOMPurify / <pre>
  //    docx / xlsx 解析器走动态 import,不预览就不进主包。
  import { marked } from 'marked';
  import DOMPurify from 'dompurify';
  import { attachmentUrl } from '$lib/api/attachments';
  import { parseCsv, CSV_MAX_ROWS, CSV_MAX_COLS } from '$lib/features/wiki/csv';

  let { item, onClose }: { item: Attachment | null; onClose: () => void } = $props();

  const kind = $derived(item ? previewKindOf(item) : null);
  const kindLabel = $derived(
    kind === 'image' ? '图片' : kind === 'pdf' ? 'PDF' : kind === 'markdown' ? 'Markdown' : kind === 'html' ? 'HTML' : kind === 'docx' ? 'Word' : kind === 'xlsx' ? 'Excel' : kind === 'csv' ? 'CSV' : kind === 'audio' ? '音频' : kind === 'video' ? '视频' : kind === 'text' ? '文本' : ''
  );

  let loading = $state(false);
  let loadError = $state('');
  let size = $state(0);
  /** image / pdf 用:blob URL(响应式,供模板渲染) */
  let previewUrl = $state('');
  /** docx 转换结果 / html 源码 / csv 用表格源 */
  let markup = $state('');
  /** 纯文本类(markdown / text)源码 */
  let plain = $state('');
  /** xlsx 各工作表 */
  let sheets = $state<{ name: string; rows: string[][] }[]>([]);
  let activeSheet = $state(0);
  /** CSV 超限提示 */
  let csvNote = $state('');
  /** 非响应式:只用来回收 blob。 */
  let rawUrl = '';

  const renderedMarkdown = $derived(kind === 'markdown' && plain ? DOMPurify.sanitize(String(marked.parse(plain))) : '');
  const currentRows = $derived(sheets[activeSheet]?.rows ?? []);

  const byteLength = (s: string) => new TextEncoder().encode(s).byteLength;

  function dropBlob() {
    if (rawUrl) URL.revokeObjectURL(rawUrl);
    rawUrl = '';
    previewUrl = '';
  }

  function humanError(e: unknown): string {
    const m = e instanceof Error ? e.message : '';
    if (/^HTTP \d+/.test(m)) return m;
    if (/[\u4e00-\u9fa5]/.test(m)) return m;
    return '跨域受限或网络不可达';
  }

  async function readInto(item: Attachment, k: PreviewKind, signal: AbortSignal) {
    // 不认识/不支持的格式先不下载 —— 避免一个 50MB 的 pptx 为了一句话被完整拉下来。
    if (k === 'markdown' || k === 'text' || k === 'html' || k === 'csv') {
      const res = await fetch(attachmentUrl(item.url), { signal, credentials: 'omit' });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const text = await res.text();
      size = byteLength(text);
      if (k === 'html') {
        markup = text;
      } else if (k === 'csv') {
        const parsed = parseCsv(text, item.file_name);
        sheets = [{ name: 'CSV', rows: parsed.rows }];
        csvNote = parsed.truncated ? `文件较大,仅显示前 ${CSV_MAX_ROWS} 行(每行最多 ${CSV_MAX_COLS} 列)` : '';
      } else if (k === 'markdown') {
        plain = text;
      } else {
        plain = text;
      }
      return;
    }
    if (k === 'docx') {
      const res = await fetch(attachmentUrl(item.url), { signal, credentials: 'omit' });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const buf = await res.arrayBuffer();
      size = buf.byteLength;
      const mammoth = (await import('mammoth')).default;
      const out = await mammoth.convertToHtml({ arrayBuffer: buf });
      markup = DOMPurify.sanitize(out.value);
      return;
    }
    if (k === 'xlsx') {
      const res = await fetch(attachmentUrl(item.url), { signal, credentials: 'omit' });
      if (!res.ok) throw new Error(`HTTP ${res.status}`);
      const buf = await res.arrayBuffer();
      size = buf.byteLength;
      const readXlsxFile = (await import('read-excel-file/browser')).default;
      const parsed = await readXlsxFile(new Blob([buf]));
      sheets = parsed.map((s) => ({
        name: s.sheet,
        rows: s.data.map((row) => row.map((cell) => (cell == null ? '' : String(cell))))
      }));
      return;
    }
    // image / pdf:一律走 blob URL
    const res = await fetch(attachmentUrl(item.url), { signal, credentials: 'omit' });
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const blob = await res.blob();
    size = blob.size;
    rawUrl = URL.createObjectURL(blob);
    previewUrl = rawUrl;
  }

  $effect(() => {
    const current = item;
    dropBlob();
    markup = '';
    plain = '';
    sheets = [];
    size = 0;
    loadError = '';
    activeSheet = 0;
    csvNote = '';
    loading = false;
    if (!current) return;
    const currentKind = previewKindOf(current);
    // 音视频直连 URL 播放,不 fetch(见组件头注释)
    if (currentKind === 'audio' || currentKind === 'video') return;
    if (!currentKind) return;
    const controller = new AbortController();
    loading = true;
    readInto(current, currentKind, controller.signal)
      .catch((e: unknown) => {
        if (e instanceof DOMException && e.name === 'AbortError') return;
        loadError = humanError(e);
      })
      .finally(() => {
        if (!controller.signal.aborted) loading = false;
      });
    return () => {
      controller.abort();
      dropBlob();
    };
  });
</script>

<svelte:window onkeydown={(event) => { if (item && event.key === 'Escape') onClose(); }} />

{#if item}
  <div class="preview-backdrop" role="presentation" onclick={onClose} onkeydown={(event) => { if (event.key === 'Enter' || event.key === ' ') onClose(); }}>
    <div class="preview-card" role="dialog" aria-modal="true" aria-label={`预览 ${item.file_name}`} tabindex="-1" onclick={(event) => event.stopPropagation()} onkeydown={(event) => event.stopPropagation()}>
      <header class="preview-head">
        {#if kindLabel}<span class="kind-chip">{kindLabel}</span>{/if}
        <span class="file-name" title={item.file_name}>{item.file_name}</span>
        <span class="file-size">{formatBytes(item.byte_size)}</span>
        <span class="flex-fill"></span>
        <a class="head-action" href={attachmentUrl(item.url)} target="_blank" rel="noreferrer">新窗口打开</a>
        <button class="head-action" type="button" aria-label="关闭预览" onclick={onClose}>×</button>
      </header>
      <div class="preview-body" class:frame-host={kind === 'html' || kind === 'pdf'}>
        {#if kind === 'audio'}
          <div class="media-wrap">
            <audio controls autoplay src={attachmentUrl(item.url)}></audio>
          </div>
        {:else if kind === 'video'}
          <div class="media-wrap">
            <!-- 用户上传的视频没有字幕轨，无法提供 captions track——a11y 规则在此为假阳性 -->
            <!-- svelte-ignore a11y_media_has_caption -->
            <video controls autoplay src={attachmentUrl(item.url)}></video>
          </div>
        {:else if kind === 'image'}
          <div class="image-wrap">
            <img src={previewUrl || attachmentUrl(item.url)} alt={item.file_name} />
          </div>
        {:else if kind === 'pdf'}
          <iframe class="frame" src={previewUrl} title={item.file_name}></iframe>
        {:else if loading}
          <div class="state-line">正在加载预览…</div>
        {:else if loadError}
          <div class="state-line">{loadError}，可尝试「新窗口打开」。</div>
        {:else if kind === 'markdown'}
          <div class="md-body">{@html renderedMarkdown}</div>
        {:else if kind === 'text'}
          <pre class="plain">{plain}</pre>
        {:else if kind === 'html'}
          <iframe class="frame" sandbox="" srcdoc={markup} title={item.file_name}></iframe>
        {:else if kind === 'docx'}
          <div class="md-body">{@html markup}</div>
        {:else if kind === 'xlsx' || kind === 'csv'}
          <div class="sheet-wrap">
            {#if csvNote}
              <div class="sheet-note">{csvNote}</div>
            {/if}
            {#if sheets.length > 1}
              <div class="sheet-tabs">
                {#each sheets as sheet, i (sheet.name)}
                  <button
                    type="button"
                    class="sheet-tab"
                    class:on={i === activeSheet}
                    onclick={() => (activeSheet = i)}
                  >{sheet.name}</button>
                {/each}
              </div>
            {/if}
            <div class="sheet-scroll">
              <table class="sheet-table">
                <tbody>
                  {#each currentRows as row, r (r)}
                    <tr>
                      {#each row as cell, c (c)}
                        <td>{cell}</td>
                      {/each}
                    </tr>
                  {/each}
                </tbody>
              </table>
            </div>
          </div>
        {:else}
          <div class="state-line">这类文件不支持在线预览，可「新窗口打开」下载后查看。</div>
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .preview-backdrop {
    position: fixed;
    inset: 0;
    z-index: 1000;
    display: grid;
    place-items: center;
    padding: 28px;
    background: var(--color-scrim);
    backdrop-filter: blur(10px);
    -webkit-backdrop-filter: blur(10px);
  }
  .preview-card {
    width: min(1080px, 94vw);
    height: min(84vh, 920px);
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: color-mix(in srgb, var(--color-surface-raised) 86%, transparent);
    backdrop-filter: blur(24px);
    -webkit-backdrop-filter: blur(24px);
    border: 1px solid color-mix(in srgb, var(--color-border) 75%, transparent);
    border-radius: var(--radius-lg);
    box-shadow: var(--shadow-popover);
  }

  .preview-head { display: flex; align-items: center; gap: 10px; flex: none; padding: 12px 16px; border-bottom: 1px solid var(--color-border-weak); }
  .kind-chip { flex: none; padding: 2px 8px; border-radius: 999px; background: var(--color-primary-soft); color: var(--color-primary-strong); font-size: 11px; font-weight: 500; }
  .file-name { min-width: 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; font-family: var(--font-mono); font-size: 13px; color: var(--color-text); }
  .file-size { flex: none; color: var(--color-text-muted); font-size: 12px; }
  .flex-fill { flex: 1; }
  .head-action { flex: none; padding: 4px 8px; border: 0; border-radius: var(--radius-sm); background: transparent; color: var(--color-text-muted); font-size: 12px; cursor: pointer; text-decoration: none; transition: color var(--transition-fast), background-color var(--transition-fast); }
  .head-action:hover { color: var(--color-text); background: var(--color-hover); }

  .preview-body { flex: 1; min-height: 0; overflow: auto; }
  .preview-body.frame-host { overflow: hidden; }
  .image-wrap { height: 100%; display: grid; place-items: center; padding: 16px; }
  .image-wrap img { max-width: 100%; max-height: 100%; object-fit: contain; border-radius: var(--radius-md); }
  .media-wrap { height: 100%; display: grid; place-items: center; padding: 24px; }
  .media-wrap audio { width: min(560px, 90%); }
  .media-wrap video { max-width: 100%; max-height: 100%; border-radius: var(--radius-md); }
  .frame { display: block; width: 100%; height: 100%; border: 0; background: #fff; }
  .state-line { display: grid; place-items: center; height: 100%; padding: 24px; color: var(--color-text-muted); font-size: 13px; line-height: 1.9; text-align: center; }

  .md-body { max-width: 860px; margin: 0 auto; padding: 28px 32px 40px; color: var(--color-text); font-size: 14px; line-height: 1.75; }
  .md-body :global(h1), .md-body :global(h2), .md-body :global(h3), .md-body :global(h4) { margin: 1.4em 0 0.5em; font-weight: 600; line-height: 1.35; }
  .md-body :global(h1) { font-size: 22px; padding-bottom: 6px; border-bottom: 1px solid var(--color-border-weak); }
  .md-body :global(h2) { font-size: 18px; }
  .md-body :global(h3) { font-size: 16px; }
  .md-body :global(h4) { font-size: 14px; }
  .md-body :global(h1:first-child), .md-body :global(h2:first-child), .md-body :global(h3:first-child) { margin-top: 0; }
  .md-body :global(p) { margin: 0.6em 0; }
  .md-body :global(a) { color: var(--color-primary-strong); }
  .md-body :global(ul), .md-body :global(ol) { margin: 0.6em 0; padding-left: 1.6em; }
  .md-body :global(li) { margin: 0.25em 0; }
  .md-body :global(code) { padding: 1px 6px; border-radius: var(--radius-sm); background: var(--color-hover); font-family: var(--font-mono); font-size: 0.88em; }
  .md-body :global(pre) { margin: 0.8em 0; padding: 12px 14px; border: 1px solid var(--color-border-weak); border-radius: var(--radius-md); background: var(--color-surface-sunken); overflow-x: auto; }
  .md-body :global(pre code) { padding: 0; background: transparent; font-size: 12.5px; line-height: 1.6; }
  .md-body :global(blockquote) { margin: 0.8em 0; padding: 4px 14px; border-left: 3px solid var(--color-border); color: var(--color-text-secondary); }
  .md-body :global(table) { margin: 0.8em 0; border-collapse: collapse; font-size: 13px; }
  .md-body :global(th), .md-body :global(td) { padding: 6px 12px; border: 1px solid var(--color-border); text-align: left; }
  .md-body :global(th) { background: var(--color-surface-sunken); font-weight: 500; }
  .md-body :global(img) { max-width: 100%; border-radius: var(--radius-md); }
  .md-body :global(hr) { margin: 1.5em 0; border: 0; border-top: 1px solid var(--color-border); }

  .plain { margin: 0; padding: 20px 24px; font-family: var(--font-mono); font-size: 12.5px; line-height: 1.7; color: var(--color-text); white-space: pre-wrap; word-break: break-word; }

  .sheet-note { flex: none; padding: 8px 14px; border-bottom: 1px solid var(--color-border-weak); color: var(--color-text-muted); font-size: 12px; }
  .sheet-wrap { display: flex; flex-direction: column; min-height: 100%; }
  .sheet-tabs { display: flex; gap: 2px; flex: none; padding: 8px 12px 0; border-bottom: 1px solid var(--color-border-weak); overflow-x: auto; }
  .sheet-tab { flex: none; padding: 5px 12px; border: 0; border-bottom: 2px solid transparent; background: transparent; color: var(--color-text-muted); font-size: 12px; cursor: pointer; }
  .sheet-tab.on { color: var(--color-text); border-bottom-color: var(--color-primary); }
  .sheet-scroll { flex: 1; min-height: 0; overflow: auto; }
  .sheet-table { border-collapse: collapse; font-size: 12.5px; color: var(--color-text); }
  .sheet-table :global(td) { padding: 4px 10px; border: 1px solid var(--color-border-weak); white-space: nowrap; max-width: 320px; overflow: hidden; text-overflow: ellipsis; }
  .sheet-table :global(tr:first-child td) { position: sticky; top: 0; background: var(--color-surface-sunken); font-weight: 500; }
</style>
