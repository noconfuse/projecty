<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { searchAll } from '$lib/api/search';
  import type { SearchResult } from '$lib/api/types';
  import { searchWikis, type WikiSearchHit } from '$lib/api/wikis';
  import { goto } from '$app/navigation';
  import Icon from '$lib/components/icons/Icon.svelte';

  let isOpen = $state(false);
  let query = $state('');
  let result = $state<SearchResult | null>(null);
  let wikiHits = $state<WikiSearchHit[]>([]);
  let loading = $state(false);
  // 键盘导航:当前高亮行在「全部结果平铺数组」entries 中的下标;-1 = 未选择。
  let activeIndex = $state(-1);

  // 必须声明成 $state:bind:this 会给它赋值,而它又出现在模板里。不声明 $state 时
  // Svelte 5 报 non_reactive_update。这里只用于 .focus(),并不需要真的响应式。
  let inputEl = $state<HTMLInputElement | undefined>(undefined);
  let bodyEl = $state<HTMLDivElement | undefined>(undefined);

  function open() {
    isOpen = true;
    query = '';
    result = null;
    wikiHits = [];
    loading = false;
    activeIndex = -1;
    setTimeout(() => inputEl?.focus(), 10);
  }
  function close() { isOpen = false; }

  let debounceTimer: ReturnType<typeof setTimeout>;
  async function onQuery(e: Event) {
    const q = (e.target as HTMLInputElement).value;
    query = q;
    clearTimeout(debounceTimer);
    if (!q.trim()) { result = null; wikiHits = []; return; }
    debounceTimer = setTimeout(async () => {
      loading = true;
      const kw = q.trim();
      // 两路搜索互不影响:一路失败不拖垮另一路
      const [all, docs] = await Promise.all([
        searchAll(kw).then((r) => r.data).catch(() => null),
        searchWikis(kw).then((r) => r.data).catch(() => [] as WikiSearchHit[]),
      ]);
      // 防抖期间输入已变化,丢弃过期响应
      if (query.trim() !== kw) return;
      result = all;
      wikiHits = docs;
      loading = false;
      activeIndex = -1;
    }, 150);
  }

  const hasResults = $derived(
    wikiHits.length > 0 ||
    (!!result && (result.projects.length > 0 || result.tasks.length > 0 || result.departments.length > 0 || result.users.length > 0)),
  );

  // 五段结果按渲染顺序平铺成跳转目标数组,键盘导航的 activeIndex 即此数组下标。
  const nWiki = $derived(wikiHits.length);
  const nProjects = $derived(result?.projects.length ?? 0);
  const nTasks = $derived(result?.tasks.length ?? 0);
  const nDepts = $derived(result?.departments.length ?? 0);
  const entries: string[] = $derived([
    ...wikiHits.map((w) => `/wiki/${w.id}`),
    ...(result?.projects.map((p) => `/projects/${p.project_key}`) ?? []),
    ...(result?.tasks.map((t) => `/tasks/${t.task_key}`) ?? []),
    ...(result?.departments.map((d) => `/departments/${d.id}`) ?? []),
    ...(result?.users.map(() => '/users') ?? []),
  ]);

  function go(to: string) { close(); goto(to); }

  // ↑/↓ 循环移动高亮;Enter 打开高亮行,未选择时开第一条(VS Code quick open 同款)。
  function onInputKeydown(e: KeyboardEvent) {
    const n = entries.length;
    if (!n) return;
    if (e.key === 'ArrowDown') {
      e.preventDefault();
      activeIndex = (activeIndex + 1) % n;
    } else if (e.key === 'ArrowUp') {
      e.preventDefault();
      activeIndex = (activeIndex - 1 + n) % n;
    } else if (e.key === 'Enter') {
      e.preventDefault();
      const to = entries[activeIndex >= 0 ? activeIndex : 0];
      if (to) go(to);
    }
  }

  // 高亮行滚进可视区(键盘移动或鼠标悬停都会触发)。
  $effect(() => {
    if (activeIndex < 0) return;
    bodyEl?.querySelector('.result-row.active')?.scrollIntoView({ block: 'nearest' });
  });

  function onKeydown(e: KeyboardEvent) {
    const isCmdK = (e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'k';
    if (isCmdK) { e.preventDefault(); isOpen ? close() : open(); return; }
    if (e.key === 'Escape' && isOpen) { e.preventDefault(); close(); }
  }
  function onOpenRequest() { open(); }

  onMount(() => {
    window.addEventListener('keydown', onKeydown);
    window.addEventListener('search-palette:open', onOpenRequest);
  });
  onDestroy(() => {
    window.removeEventListener('keydown', onKeydown);
    window.removeEventListener('search-palette:open', onOpenRequest);
  });
</script>

{#if isOpen}
  <!-- role="dialog" 放在卡片上,不放遮罩:放遮罩上时读屏软件会把整块遮罩当成对话框念,
       而且遮罩不可聚焦,于是同时触发 a11y_interactive_supports_focus。
       2026-10-01 与 Modal.svelte / ModalSheet.svelte 对齐。
       两个 onkeydown 都刻意收窄成 target === currentTarget,且只认 Enter/Space:
       Escape 一律放行 —— 关闭只走下面 script 里那个 window keydown 一个出口,
       否则焦点在输入框里时按 Esc 会关不掉。 -->
  <div
    class="scrim"
    role="presentation"
    onclick={close}
    onkeydown={(event) => {
      if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
        event.preventDefault();
        close();
      }
    }}
  >
    <div
      class="palette"
      role="dialog"
      aria-modal="true"
      aria-label="全局搜索"
      tabindex="-1"
      onclick={(event) => event.stopPropagation()}
      onkeydown={(event) => {
        if (event.target === event.currentTarget && (event.key === 'Enter' || event.key === ' ')) {
          event.stopPropagation();
        }
      }}
    >
      <div class="palette-head">
        <Icon name="search" size={15} />
        <input
          bind:value={query}
          oninput={onQuery}
          onkeydown={onInputKeydown}
          bind:this={inputEl}
          placeholder="搜索项目、任务、文档、用户…"
          autocomplete="off"
          spellcheck={false}
          aria-label="搜索项目、任务、文档、用户"
        />
        <!-- esc 徽标是可点关闭的,所以它得带上按钮语义 + 键盘路径。
             写法照抄 DatePicker.svelte 的 .dp-clear(仓库里同一类「可点的非 button 元素」)。
             样式零改动:还是 <kbd>,选择器 .palette-head kbd 不用动。 -->
        <kbd
          role="button"
          tabindex="0"
          aria-label="关闭搜索"
          onclick={close}
          onkeydown={(event) => {
            if (event.key === 'Enter' || event.key === ' ') {
              event.preventDefault();
              close();
            }
          }}
        >esc</kbd>
      </div>
      <div class="palette-body" bind:this={bodyEl}>
        {#if !query.trim()}
          <div class="hint">输入关键词，或按 <kbd>Cmd</kbd>+<kbd>K</kbd> 唤出搜索</div>
        {:else if loading}
          <div class="hint">搜索中…</div>
        {:else if !hasResults}
          <div class="hint">未找到匹配结果</div>
        {:else}
          {#if wikiHits.length}
            <section>
              <header>文档 ({wikiHits.length})</header>
              {#each wikiHits as item, i}
                <button
                  class="result-row"
                  class:active={i === activeIndex}
                  onmouseenter={() => (activeIndex = i)}
                  onclick={() => go(`/wiki/${item.id}`)}
                >
                  <Icon name="book" size={13} />
                  <span class="row-main">
                    <span>{item.title}</span>
                    {#if item.snippet && item.snippet !== item.title}<span class="row-snippet">{item.snippet}</span>{/if}
                  </span>
                </button>
              {/each}
            </section>
          {/if}
          {#if result?.projects.length}
            <section>
              <header>项目 ({result.projects.length})</header>
              {#each result.projects as item, i}
                {@const idx = nWiki + i}
                <button
                  class="result-row"
                  class:active={idx === activeIndex}
                  onmouseenter={() => (activeIndex = idx)}
                  onclick={() => go(`/projects/${item.project_key}`)}
                >
                  <code>{item.project_key}</code>
                  <span class="row-main">
                    <span>{item.name}</span>
                    {#if item.snippet}<span class="row-snippet">{item.snippet}</span>{/if}
                  </span>
                </button>
              {/each}
            </section>
          {/if}
          {#if result?.tasks.length}
            <section>
              <header>任务 ({result.tasks.length})</header>
              {#each result.tasks as item, i}
                {@const idx = nWiki + nProjects + i}
                <button
                  class="result-row"
                  class:active={idx === activeIndex}
                  onmouseenter={() => (activeIndex = idx)}
                  onclick={() => go(`/tasks/${item.task_key}`)}
                >
                  <code>{item.task_key}</code>
                  <span class="row-main">
                    <span>{item.title}</span>
                    {#if item.snippet}<span class="row-snippet">{item.snippet}</span>{/if}
                  </span>
                </button>
              {/each}
            </section>
          {/if}
          {#if result?.departments.length}
            <section>
              <header>部门 ({result.departments.length})</header>
              {#each result.departments as item, i}
                {@const idx = nWiki + nProjects + nTasks + i}
                <button
                  class="result-row"
                  class:active={idx === activeIndex}
                  onmouseenter={() => (activeIndex = idx)}
                  onclick={() => go(`/departments/${item.id}`)}
                >
                  <code>{item.code}</code>
                  <span>{item.name}</span>
                </button>
              {/each}
            </section>
          {/if}
          {#if result?.users.length}
            <section>
              <header>用户 ({result.users.length})</header>
              {#each result.users as item, i}
                {@const idx = nWiki + nProjects + nTasks + nDepts + i}
                <button
                  class="result-row"
                  class:active={idx === activeIndex}
                  onmouseenter={() => (activeIndex = idx)}
                  onclick={() => go(`/users`)}
                >
                  <span>{item.display_name}</span>
                  <code>{item.account}</code>
                </button>
              {/each}
            </section>
          {/if}
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .scrim {
    position: fixed; inset: 0; z-index: 1000;
    background: var(--color-scrim);
    display: grid; place-items: start center;
    padding-top: 15vh;
    animation: scrim-in 120ms ease-out;
  }
  @keyframes scrim-in { from { opacity: 0 } to { opacity: 1 } }

  .palette {
    width: min(560px, 92vw);
    max-height: 60vh;
    background: var(--color-surface);
    border: 1px solid var(--color-border-strong);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-modal);
    display: flex; flex-direction: column;
    overflow: hidden;
    animation: palette-in 140ms cubic-bezier(.16,.84,.44,1);
  }
  @keyframes palette-in { from { transform: translateY(-8px); opacity: 0 } to { transform: translateY(0); opacity: 1 } }

  .palette-head {
    display: flex; align-items: center; gap: 10px;
    padding: 12px 14px;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .palette-head :global(svg) { color: var(--color-text-muted); flex: none; }
  .palette-head input {
    flex: 1; min-width: 0;
    border: 0; outline: none; background: transparent;
    font-size: 14px; color: var(--color-text);
  }
  .palette-head input::placeholder { color: var(--color-text-muted); }
  .palette-head kbd {
    font-family: var(--font-mono);
    font-size: 11px; color: var(--color-text-muted);
    padding: 2px 6px; border-radius: 4px;
    border: 1px solid var(--color-border);
    background: var(--color-surface-sunken);
    cursor: pointer;
  }

  .palette-body {
    flex: 1; overflow-y: auto; padding: 6px 0;
  }
  .hint {
    padding: 32px 18px;
    text-align: center; color: var(--color-text-muted);
    font-size: 13px;
  }
  .hint kbd {
    font-family: var(--font-mono);
    font-size: 11px;
    padding: 1px 5px; border-radius: 3px;
    border: 1px solid var(--color-border);
    background: var(--color-surface-sunken);
    margin: 0 2px;
  }

  section header {
    padding: 8px 14px 4px;
    font-size: 11px; color: var(--color-text-muted);
    letter-spacing: 0.05em;
  }
  .result-row {
    display: flex; align-items: center; gap: 10px;
    width: 100%; padding: 8px 14px;
    border: 0; background: transparent;
    cursor: pointer; text-align: left;
    font-size: 13px; color: var(--color-text);
    transition: background-color var(--transition-fast);
  }
  .result-row:hover,
  .result-row.active { background: var(--color-hover); }
  .result-row code {
    font-family: var(--font-mono);
    font-size: 11px; color: var(--color-primary-strong);
  }
  .result-row span {
    overflow: hidden; text-overflow: ellipsis; white-space: nowrap;
    flex: 1;
  }
  .result-row :global(svg) { color: var(--color-text-muted); flex: none; }
  .row-main { display: grid; gap: 1px; min-width: 0; }
  .row-snippet { font-size: 12px; color: var(--color-text-muted); }
</style>
