<script lang="ts">
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import PublicMarkdown from '$lib/features/wiki/PublicMarkdown.svelte';
  import { listDocTemplates, type DocTemplateView } from '$lib/api/doc-templates';

  /**
   * 文档模板**选择器**（docs/20 §7）。
   *
   * ⚠️ 这里**只做一件事：选**。2026-10-09 用户明确要求把另外两件事搬出去：
   *   - 「另存为模板」→ 编辑器顶栏那个下拉里的一项（`wiki/[wikiId]/+page.svelte` 的 `saveAsTemplate`）；
   *   - 「重命名 / 删除」→ 独立的 `DocTemplateManager.svelte`。
   *   原来三件事挤在一个弹窗里，用户原话：「选择模板就选择模板，搞那么多乱七八糟的干什么」。
   *   ⇒ **别再把写操作加回来**。
   *
   * 呈现：**两/三列卡片**（`auto-fill` 自适应），每张卡直接把模板正文**渲染出来**
   *   （`PublicMarkdown` + `compact`）。
   *   ⚠️ 别退回 `<pre>{tpl.source}</pre>` —— 铺源码看着像代码编辑器，
   *      用户要的是「直接看到模板真实渲染后的形态」。
   *
   * ⚠️ 门禁在**调用方**：顶栏那个下拉的菜单项已经判过 `writeEnabled && !wiki.is_builtin`
   *   （只读文档 / 内置手册不给入口 —— 套用必然失败，给了比不给更糟）。所以这里**不自带** `canWrite`。
   *   ⚠️ 同理，「套用 = 整段替换，正文非空要先确认」也搬到了调用方 `applyDocTemplate`：
   *      确认框要说模板名，而这个组件只知道自己在选哪一个，不知道当前文档有多满。
   *
   * ⚠️ 模板是**全局共享**的（表里没有 project_id / department_id），这里不做任何可见性过滤。
   *
   * 交互：卡片**整块可点**（透明的 `.card-hit` 按钮盖住整张卡）—— 点下去就是「选这个」。
   *   ⚠️ 2026-10-09 用户否掉了页脚那个常显的「用这个」按钮（原话「也太丑了，我觉得不需要这个引导，
   *      只需要选中确认就行」）⇒ **别再把它加回来**。卡片「可点」的反馈改由卡片自己的
   *      `:hover / :focus-within` 给（见样式里的说明）。
   */
  let {
    open = false,
    onApply,
    onClose,
  }: {
    open?: boolean;
    onApply: (tpl: DocTemplateView) => void;
    onClose: () => void;
  } = $props();

  let templates = $state<DocTemplateView[]>([]);
  let loading = $state(false);
  let failed = $state(false);

  async function load() {
    loading = true;
    failed = false;
    try {
      templates = (await listDocTemplates()).data;
    } catch (e) {
      failed = true;
      console.error('[docTemplates] 模板列表加载失败', e);
    } finally {
      loading = false;
    }
  }

  // 每次打开都重新拉一次：模板是全局共享的，别人随时可能加了一个。
  // ⚠️ 依赖只有 `open`；`load()` 里全是「写」没有「读」，不会自己触发自己。
  $effect(() => {
    if (!open) return;
    void load();
  });

  // 按 category 分组：组顺序 = 首次出现顺序（后端内置在前 ⇒ 产品资产组天然在前，
  // 用户自建的「通用」组在后）；组内保持后端排序（内置在前、再按标题），不再重排。
  const groups = $derived.by(() => {
    const map = new Map<string, DocTemplateView[]>();
    for (const tpl of templates) {
      const list = map.get(tpl.category) ?? [];
      list.push(tpl);
      map.set(tpl.category, list);
    }
    return [...map.entries()];
  });
</script>

<ModalSheet {open} title="选择模板" width={900} {onClose}>
  {#snippet body()}
    {#if loading}
      <p class="state-hint">加载中…</p>
    {:else if failed}
      <p class="state-hint">加载失败，请稍后重试。</p>
    {:else if templates.length === 0}
      <p class="state-hint">还没有模板。可以在编辑器顶栏的模板菜单里选「另存为模板」把当前文档存成一个。</p>
    {:else}
      <div class="tpl-groups">
        {#each groups as [category, items] (category)}
          <section class="tpl-group">
            <!-- 只有一组（全是「通用」）时不显示组标题，少一层噪音 -->
            {#if groups.length > 1}<div class="group-label">{category}</div>{/if}
            <ul class="tpl-grid">
              {#each items as tpl (tpl.id)}
                <li class="tpl-card">
                  <div class="card-head">
                    <span class="card-title" title={tpl.title}>{tpl.title}</span>
                    {#if tpl.is_builtin}<span class="badge">内置</span>{/if}
                  </div>
                  {#if tpl.description}
                    <p class="card-desc" title={tpl.description}>{tpl.description}</p>
                  {/if}
                  <!-- 渲染后的正文缩略图（`pointer-events: none` 见样式里的说明） -->
                  <div class="card-body">
                    <PublicMarkdown markdown={tpl.source} compact />
                  </div>
                  <!-- 整卡可点 = 一个**绝对定位的透明按钮**盖住卡片，而不是把卡片本身做成 <button>：
                       卡片里是渲染后的正文，可能含 <a>（任务引用 / 文档链接），
                       `<a>` 套在 `<button>` 里是非法嵌套。 -->
                  <button
                    class="card-hit"
                    type="button"
                    onclick={() => onApply(tpl)}
                    aria-label="套用模板：{tpl.title}"
                  ></button>
                </li>
              {/each}
            </ul>
          </section>
        {/each}
      </div>
    {/if}
  {/snippet}

  {#snippet foot()}
    <button class="btn btn-secondary" type="button" onclick={onClose}>关闭</button>
  {/snippet}
</ModalSheet>

<style>
  /* 模态外壳（scrim / 卡片 / 标题栏 / 底栏）已收口到 ModalSheet.svelte */

  .state-hint { margin: 0; padding: 8px 0; color: var(--color-text-muted); font-size: 13px; }

  .tpl-groups { display: grid; gap: 18px; }
  .tpl-group { display: grid; gap: 8px; }
  .group-label { font-size: 12px; font-weight: 500; letter-spacing: 0.04em; color: var(--color-text-muted); }

  .tpl-grid {
    list-style: none;
    margin: 0;
    padding: 0;
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(240px, 1fr));
    gap: 12px;
  }
  .tpl-card {
    position: relative;
    display: flex;
    flex-direction: column;
    min-width: 0;
    padding: 12px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-md);
    background: var(--color-surface);
    transition: border-color var(--transition-fast);
  }
  /* 悬停 / 键盘聚焦的反馈。
     ⚠️ 原来「可点」这件事是靠页脚那个「用这个」按钮变主色提示的。2026-10-09 用户否掉了那个按钮
        （原话「也太丑了，我觉得不需要这个引导，只需要选中确认就行」）⇒ 卡片**整块可点**成了唯一入口，
        反馈必须由卡片自己给，否则就只剩「光标变手型」这一个提示了。
     ⚠️ 用 `:focus-within` 而不是 `:focus`：焦点落在卡内那个透明的 `.card-hit` 按钮上，
        卡片本身永远拿不到 `:focus`。 */
  .tpl-card:hover,
  .tpl-card:focus-within { border-color: var(--color-primary); }

  .card-head { display: flex; align-items: center; gap: 6px; min-width: 0; }
  .card-title {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-size: 13px;
    font-weight: 600;
  }
  /* 「内置」角标。⚠️ 不用主色：它不是状态，只是个来源说明，抢眼会让人以为要优先选它。 */
  .badge {
    flex: none;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--color-hover);
    color: var(--color-text-muted);
    font-size: 11px;
  }
  .card-desc {
    margin: 4px 0 0;
    overflow: hidden;
    color: var(--color-text-muted);
    font-size: 11.5px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  /* 渲染后的正文缩略图。
     ⚠️ `pointer-events: none` 是**必须**的：正文里可能带链接（如 `[ALT6-1](/tasks/ALT6-1)`），
        不关掉的话点在链接上会跳走，而不是选中这张卡。
     ⚠️ `flex: 1` 让同一行的卡片正文等高（栅格看起来才齐）。
     ⚠️⚠️ **正文区上面不要再叠任何浮层**：第一版把「用这个」绝对定位浮在右下角，实测会盖住
        正文最后一行（SOP 的表格行、会议纪要的「记录人：」）—— 缩略图本来就窄，再压一块就看不全了。
        ⇒ 现在整张卡可点，正文区**干净**，什么也不往上放。 */
  .card-body {
    position: relative;
    flex: 1;
    margin-top: 10px;
    max-height: 168px;
    overflow: hidden;
    padding: 10px 12px;
    border: 1px solid var(--color-border-weak);
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
    pointer-events: none;
  }
  /* 底部渐隐：告诉人「下面还有」，而不是硬切一刀。 */
  .card-body::after {
    content: '';
    position: absolute;
    right: 0;
    bottom: 0;
    left: 0;
    height: 28px;
    background: linear-gradient(transparent, var(--color-surface-sunken));
  }

  .card-hit {
    position: absolute;
    inset: 0;
    padding: 0;
    border: 0;
    border-radius: var(--radius-md);
    background: transparent;
    cursor: pointer;
  }
  .card-hit:focus-visible { outline: 2px solid var(--color-primary); outline-offset: -2px; }

</style>
