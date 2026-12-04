<script lang="ts">
  // Milkdown Crepe WYSIWYG 协同编辑器
  //   - 编辑真源: Y.Doc 的 XmlFragment('prosemirror'), 经 @milkdown/plugin-collab 绑定 (ySync + yUndo + 远程光标)
  //   - markdown 镜像: 每次 markdownUpdated 以最小 diff 写入 Y.Text('content'),
  //     供后端 AST 派生/搜索/导出读取 (后端零改动)
  //   - 旧格式迁移: 父组件在 WS synced 后调 syncAndSeed, 空 fragment 时用 Y.Text 旧内容/种子灌入
  //   - 图片经 Crepe image-block 上传通道 (onUpload); 非图片文件在捕获阶段拦截, 上传后插链接节点
  import * as Y from 'yjs';
  import type { Awareness } from 'y-protocols/awareness';
  import { Crepe } from '@milkdown/crepe';
  import { collab, collabServiceCtx, type CollabService } from '@milkdown/plugin-collab';
  import { listWikiAnnotations, createWikiAnnotation, resolveWikiAnnotation, deleteWikiAnnotation, type WikiAnnotation } from '$lib/api/wikis';
  // ⚠️ Svelte 保留 `$` 前缀，不能直接 `import { $prose }`（报 dollar_prefix_invalid）——
  //    与本文件既有的 `$nodeSchema as nodeSchemaFactory` 一样，用别名导入。
  import { commandsCtx, editorViewCtx, editorViewOptionsCtx } from '@milkdown/kit/core';
  import type { Ctx } from '@milkdown/kit/ctx';
  import { addBlockTypeCommand, clearTextInCurrentBlockCommand, codeBlockSchema } from '@milkdown/kit/preset/commonmark';
  import { insert, $prose as prosePlugin } from '@milkdown/kit/utils';
  import { Plugin, PluginKey, TextSelection, type EditorState } from '@milkdown/kit/prose/state';
  import { Decoration, DecorationSet, type EditorView } from '@milkdown/kit/prose/view';
  import { $nodeSchema as nodeSchemaFactory } from '@milkdown/utils';
  import '@milkdown/crepe/theme/common/style.css';
  import '@milkdown/crepe/theme/frame-dark.css';
  import { HighlightStyle, syntaxHighlighting } from '@codemirror/language';
  import { tags } from '@lezer/highlight';
  import { meStore } from '$lib/features/auth/me.svelte';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';
  import { attachmentLinkOf, type PreviewKind } from '$lib/features/wiki/attachment-preview';
  import type { MentionPopupState } from '$lib/features/wiki/mention-popup';
  import { DOMParser as ProseMirrorDOMParser, Fragment, type Node as ProseMirrorNode, type Schema } from '@milkdown/kit/prose/model';
  import { planTablePaste } from '$lib/features/wiki/table-paste';
  import { renderMermaid } from '$lib/features/wiki/mermaid';

  // 代码块复制按钮：crepe 自带的是 Material 风格 svg + 文字，这里换成站内统一的
  // 24 网格 stroke 图标（copy / check，与 components/icons/Icon.svelte 同款 path）。
  // 文字用 CSS font-size:0 藏掉（crepe 的 `copyText: ''` 会 fallback 成 "Copy"）。
  const codeCopyIcon = (d: string) =>
    `<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="${d}" /></svg>`;
  const CODE_COPY_ICON = codeCopyIcon('M9 9h10a1 1 0 0 1 1 1v10a1 1 0 0 1-1 1H9a1 1 0 0 1-1-1V10a1 1 0 0 1 1-1ZM5 15H4a1 1 0 0 1-1-1V4a1 1 0 0 1 1-1h10a1 1 0 0 1 1 1v1');
  const CODE_CHECK_ICON = codeCopyIcon('M20 6 9 17l-5-5');

  // 覆盖 Crepe image-block 的 markdown 序列化 (同名 key 后注册者生效, 见 @milkdown/core nodesCtx):
  // 官方把缩放比例 ratio 写进图片 alt (![1.00](url)), 污染文档源码与后端 AST;
  // 这里恢复 alt 的本来语义 (文件名/描述), ratio 不再持久化, 旧文档的数字 alt 解析时丢弃。
  const imageBlockSchemaOverride = nodeSchemaFactory('image-block', () => ({
    inline: false,
    group: 'block',
    selectable: true,
    draggable: true,
    isolating: true,
    marks: '',
    atom: true,
    priority: 100,
    attrs: {
      src: { default: '', validate: 'string' },
      caption: { default: '', validate: 'string' },
      ratio: { default: 1, validate: 'number' },
      alt: { default: '', validate: 'string' }
    },
    parseDOM: [
      {
        tag: 'img[data-type="image-block"]',
        getAttrs: (dom) => ({
          src: dom.getAttribute('src') || '',
          caption: dom.getAttribute('caption') || '',
          ratio: Number(dom.getAttribute('ratio') ?? 1),
          alt: dom.getAttribute('alt') || ''
        })
      }
    ],
    toDOM: (node) => ['img', { 'data-type': 'image-block', ...node.attrs }],
    parseMarkdown: {
      match: ({ type }) => type === 'image-block',
      runner: (state, node, type) => {
        state.addNode(type, {
          src: node.url as string,
          caption: (node.title as string) || '',
          ratio: 1,
          alt: (node.alt as string) || ''
        });
      }
    },
    toMarkdown: {
      match: (node) => node.type.name === 'image-block',
      runner: (state, node) => {
        state.openNode('paragraph');
        state.addNode('image', undefined, undefined, {
          title: node.attrs.caption,
          url: node.attrs.src,
          alt: node.attrs.alt
        });
        state.closeNode();
      }
    }
  }));

  let {
    ydoc = null,
    awareness = null,
    readonly = false,
    /** 文档 id:非空时加载/创建行内批注(标注浮层) */
    wikiId = null,
    onMarkdownChange = () => {},
    onReady = () => {},
    onImageUpload = null,
    onFileUpload = null,
    onPreviewLink = null,
    onTaskRef = null,
    onMentionState = null
  }: {
    ydoc?: Y.Doc | null;
    awareness?: Awareness | null;
    /** 权限热变更时进入只读态 */
    readonly?: boolean;
    /** 文档 id:非空时加载/创建行内批注 */
    wikiId?: string | null;
    /** 本地/远端任何编辑导致序列化 markdown 变化时触发 */
    onMarkdownChange?: (markdown: string) => void;
    /** collab 服务连接完成 (此后 syncAndSeed/replaceContent 可用) */
    onReady?: () => void;
    /** 图床上传: 返回可嵌入 URL; 返回 null 表示放弃插入 */
    onImageUpload?: ((file: File) => Promise<{ url: string; name: string } | null>) | null;
    /** 附件上传: 返回可嵌入 URL; 返回 null 表示放弃插入 */
    onFileUpload?: ((file: File) => Promise<{ url: string; name: string } | null>) | null;
    /** 点击正文里的附件链接: 交给父组件弹预览 (编辑器自己不导航) */
    onPreviewLink?: ((target: { url: string; name: string }) => void) | null;
    /** 点击正文里的**任务 Key**（如 ALT6-12）：交给父组件跳转（编辑器自己不导航） */
    onTaskRef?: ((taskKey: string) => void) | null;
    /**
     * 正文里 `@人` 的**内联自动补全**状态变化（`null` = 当前不在选人状态，浮层该关）。
     * 宿主据此渲染浮层并处理上下键 / Enter / Esc —— 编辑器自己不渲染、不拦键。
     */
    onMentionState?: ((state: MentionPopupState | null) => void) | null;
  } = $props();

  // ---------- 编辑器生命周期 ----------
  // 关键原则:Crepe 实例/DOM 只创建一次 (依赖 hostEl),ydoc/awareness 切换只换 collab 绑定,
  // 绝不 teardown 重建。因为 Svelte $effect cleanup 不支持 await,
  // 旧 editor.destroy() 异步执行会在新 create() 填好 DOM 后再清一次 → 正文区消失。
  // 组件卸载时才真正 destroy。

  let hostEl = $state<HTMLDivElement | null>(null);
  let uploading = $state(0);

  // ⚠️ crepe / collabService 必须是 $state —— 下面「重绑 collab」的 $effect 靠读它们
  //    建立依赖。写成普通 let 时读取不产生依赖，effect 只会跑一次（2026-10-02 修）。
  let crepe = $state<Crepe | null>(null);
  let collabService = $state<CollabService | null>(null);
  let ready = false;

  // 让 markdownUpdated 监听器通过 ref 读当前 ydoc (监听器只注册一次,不随 ydoc 叠加)
  const currentDoc = { value: null as Y.Doc | null };
  const currentOnChange = { value: (_md: string) => {} };

  // ---------- 行内批注（标注浮层） ----------
  // 批注数据按 wikiId 加载;decoration 插件通过 ref 读当前列表(插件只挂载一次,读 prop 会拿到旧值)。
  let annotations = $state<WikiAnnotation[]>([]);
  const currentAnnotations = { value: [] as WikiAnnotation[] };
  /** 标注输入浮层(null=关闭) */
  let annotComposer = $state<{ from: number; to: number; anchor: string; x: number; y: number } | null>(null);
  let annotDraft = $state('');
  let annotSubmitting = $state(false);
  /** 正在查看的批注浮层(x/y 相对编辑器容器) */
  let annotView = $state<{ id: string; x: number; y: number } | null>(null);
  const annotViewObj = $derived.by(() => {
    const v = annotView;
    return v ? annotations.find((a) => a.id === v.id) ?? null : null;
  });
  // 与后端口径一致(annotations.rs resolve/delete):批注作者本人,或对文档有写权限的人可操作。
  // 组件 readonly=true 即表示当前用户对该文档无写权限(全局 public 文档的非创建者等)。
  const canOperateAnnotation = (a: WikiAnnotation) =>
    !!meStore.current && (a.author_id === meStore.current.id || meStore.isAdmin || !readonly);

  $effect(() => {
    const id = wikiId;
    currentAnnotations.value = [];
    annotations = [];
    if (!id) return;
    void listWikiAnnotations(id)
      .then((res) => {
        currentAnnotations.value = res.data;
        annotations = res.data;
      })
      .catch(() => { /* 批注加载失败不打断编辑 */ });
  });

  // 批注是异步加载的,常晚于编辑器就绪 —— decoration 插件只在 doc/selection 变化时重算,
  // 列表到了但没有任何 state 变化 → 高亮不出现。批注列表每次变化后派发一个空事务强制重算。
  $effect(() => {
    void annotations;
    const view = decorationView;
    if (view) view.dispatch(view.state.tr);
  });

  // 输入/查看浮层打开关闭时,对应的区间高亮 decoration 需要随之出现/消失;
  // 点外部/Esc 关浮层不经过编辑器事务,这里同样用空事务强制重算。
  $effect(() => {
    void annotComposer;
    void annotView;
    const view = decorationView;
    if (view) view.dispatch(view.state.tr);
  });

  /** 把批注锚点映射到当前 doc 的区间:优先按存的 position 取文本比对,漂移则按 anchor_text 搜索回退。 */
  function locateAnnotation(doc: EditorState['doc'], a: WikiAnnotation): { from: number; to: number } | null {
    const from = Math.max(0, a.from_pos);
    const to = Math.max(from, a.to_pos);
    const docLen = doc.content.size;
    if (to <= docLen) {
      const text = doc.textBetween(from, to, ' ', ' ').replace(/\s+/g, ' ').trim();
      if (text && text === a.anchor_text.replace(/\s+/g, ' ').trim()) return { from, to };
    }
    if (a.anchor_text) {
      const found = findTextInDoc(doc, a.anchor_text);
      if (found) return found;
    }
    return null;
  }

  function findTextInDoc(doc: EditorState['doc'], text: string): { from: number; to: number } | null {
    const needle = text.replace(/\s+/g, ' ').trim();
    if (!needle) return null;
    let found: { from: number; to: number } | null = null;
    doc.descendants((node, pos) => {
      if (found || !node.isText || !node.text) return;
      const idx = node.text.replace(/\s+/g, ' ').indexOf(needle);
      if (idx >= 0) found = { from: pos + idx, to: pos + idx + needle.length };
    });
    return found;
  }

  /** 浮层定位:锚定区间 [from,to] 首行顶边,浮层靠 CSS translateY(calc(-100% - 6px)) 向上展开 ——
     在文本上方,不遮住被批注/被选中的正文;x 钳制在容器内。
     coordsAtPos 是视口坐标;浮层 absolute 的包含块是 .editor-wrap(hostEl 的父级),坐标相对它换算。
     注意终点取 to-1:批注 icon widget 正好落在 to 上,coordsAtPos(to) 会返回上浮后的 icon 矩形,浮层被带偏。 */
  function popupPosAbove(view: EditorView, from: number, to: number): { x: number; y: number } {
    const host = (hostEl?.parentElement ?? view.dom).getBoundingClientRect();
    const startRect = view.coordsAtPos(from);
    const endRect = view.coordsAtPos(Math.max(from, to - 1));
    const x = Math.max(8, Math.min(startRect.left - host.left, host.width - 292));
    const y = Math.min(startRect.top, endRect.top) - host.top;
    return { x, y };
  }

  /** 批注图标(Crepe 工具条用内联 SVG)。 */
  const ANNOT_ICON = '<svg width="14" height="14" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round"><path d="M12.6 3.4a1.6 1.6 0 0 0-2.3 0l-6 6-1 3.3 3.3-1 6-6a1.6 1.6 0 0 0 0-2.3z"/><path d="M8 2v12"/></svg>';

  /** Crepe 选中工具条的「标注」按钮:拿当前选区,收起选区(让工具条消失),打开批注输入浮层。 */
  function openAnnotComposerFromToolbar(ctx: Ctx) {
    if (!wikiId || readonly) return;
    const view = ctx.get(editorViewCtx);
    const { from, to } = view.state.selection;
    const start = Math.min(from, to);
    const end = Math.max(from, to);
    const anchor = view.state.doc.textBetween(start, end, ' ', ' ').trim();
    if (!anchor || start === end) return;
    const { x, y } = popupPosAbove(view, start, end);
    annotView = null;
    annotComposer = { from: start, to: end, anchor, x, y };
    // 收起选区:Crepe 工具条只在非空选区时显示,让它隐藏,只留批注输入浮层
    view.dispatch(view.state.tr.setSelection(TextSelection.create(view.state.doc, end)));
  }

  /** 批注输入浮层无按钮:Enter 保存(Shift+Enter 换行;isComposing 防中文输入法选词误存)、Esc 取消。 */
  function annotComposerKeydown(e: KeyboardEvent) {
    if (e.isComposing) return;
    if (e.key === 'Enter' && !e.shiftKey) {
      e.preventDefault();
      if (!annotSubmitting) void submitAnnotation();
    } else if (e.key === 'Escape') {
      e.preventDefault();
      annotComposer = null;
    }
  }

  /** textarea 挂载即聚焦(动态插入的元素 autofocus 属性不保证生效,用 action 兜底)。 */
  function focusOnMount(node: HTMLElement) {
    node.focus();
  }

  // 点击浮层外任意处关闭批注浮层(输入/查看都关)。capture 阶段拦截;点在浮层内或批注 icon 上不算外部。
  // 开启浮层的那个点击先于监听挂载派发完,不会自我关闭。
  $effect(() => {
    if (!annotComposer && !annotView) return;
    const onDown = (e: PointerEvent) => {
      const t = e.target as HTMLElement | null;
      if (t?.closest?.('.annot-composer, .annot-view, .wiki-annot-icon')) return;
      annotComposer = null;
      annotView = null;
    };
    window.addEventListener('pointerdown', onDown, true);
    return () => window.removeEventListener('pointerdown', onDown, true);
  });

  async function submitAnnotation() {
    if (!annotComposer || !wikiId || !annotDraft.trim()) return;
    annotSubmitting = true;
    try {
      const res = await createWikiAnnotation(wikiId, {
        from_pos: annotComposer.from,
        to_pos: annotComposer.to,
        anchor_text: annotComposer.anchor,
        body: annotDraft.trim(),
      });
      currentAnnotations.value = [...currentAnnotations.value, res.data];
      annotations = currentAnnotations.value;
      annotComposer = null;
      annotDraft = '';
    } catch { /* 失败保留输入,不打断 */ } finally {
      annotSubmitting = false;
    }
  }

  async function onResolveAnnotation(a: WikiAnnotation) {
    try {
      const res = await resolveWikiAnnotation(a.id, !a.resolved_at);
      currentAnnotations.value = currentAnnotations.value.map((x) => (x.id === a.id ? res.data : x));
      annotations = currentAnnotations.value;
    } catch { /* 忽略 */ }
  }

  async function onDeleteAnnotation(a: WikiAnnotation) {
    try {
      await deleteWikiAnnotation(a.id);
      currentAnnotations.value = currentAnnotations.value.filter((x) => x.id !== a.id);
      annotations = currentAnnotations.value;
      annotView = null;
    } catch { /* 忽略 */ }
  }

  const PALETTE = ['#f9826c', '#61afef', '#98c379', '#c678dd', '#e5c07b', '#56b6c2', '#d19a66', '#be5046'];

  function colorFor(id: string): string {
    let h = 0;
    for (let i = 0; i < id.length; i++) h = (h * 31 + id.charCodeAt(i)) | 0;
    return PALETTE[Math.abs(h) % PALETTE.length];
  }

  /**
   * 媒体宽度存在协同文档**自己的一个 `Y.Map`** 里：key = 附件链接的 href，value = 像素宽。
   *
   * 为什么必须另开一块地方：媒体在文档里是一条**普通 markdown 链接** `[名](url)`，
   * 链接身上没有属性可放宽度（图片能记住，是因为它在文档里是个带 `ratio` 属性的 `image-block` 节点）。
   * 这份 Y.Doc 上本来就有两个 root type —— `prosemirror`（正文真源）与 `content`（markdown 镜像），
   * 加第三个是同一个形状，**不动 markdown、不动正文、不动后端**。
   *
   * 为什么后端零改动：`wiki/collab.rs` 落库走 `crdt::encode_state`
   * = `encode_state_as_update_v1(&StateVector::default())` —— **整份 doc 全量编码**，
   * 任何 root type 都会一起存；前端 provider 订阅的也是整份 doc 的 `update`（不限 root type）。
   *
   * ⚠️ 两条已知会丢宽度的路径，都是「从 markdown 重建整个 doc」，与 root type 无关：
   *    ① REST 降级保存（WS 断开时的自动保存，`service.rs:906`）；
   *    ② 版本回滚（`versions.rs:191`）。
   */
  const MEDIA_WIDTH_ROOT = 'wiki-media-width';

  /** 最小 diff 写入 YText 镜像: 避免整段 delete+insert 打爆 CRDT 历史 */
  function applyTextDiff(yt: Y.Text, oldVal: string, newVal: string) {
    let start = 0;
    const minLen = Math.min(oldVal.length, newVal.length);
    while (start < minLen && oldVal[start] === newVal[start]) start++;
    let endOld = oldVal.length;
    let endNew = newVal.length;
    while (endOld > start && endNew > start && oldVal[endOld - 1] === newVal[endNew - 1]) {
      endOld--;
      endNew--;
    }
    if (start === endOld && start === endNew) return;
    yt.doc!.transact(() => {
      if (start < endOld) yt.delete(start, endOld - start);
      if (start < endNew) yt.insert(start, newVal.slice(start, endNew));
    });
  }

  /** 绑定/重绑 collab 服务到指定 ydoc+awareness (创建完成与后续切换共用) */
  function bindCollab(doc: Y.Doc, aw: Awareness) {
    if (!collabService) return;
    // 更新 ref (markdownUpdated 监听器只读 ref,不叠加注册)
    currentDoc.value = doc;
    currentOnChange.value = onMarkdownChange;
    bindMediaWidths(doc);

    const me = meStore.current;
    aw.setLocalStateField('user', {
      name: me?.display_name || me?.account || '协作者',
      color: colorFor(me?.id ?? String(aw.clientID))
    });

    collabService.disconnect();
    collabService.bindDoc(doc).setAwareness(aw).connect();
  }

  /** 当前已绑到哪一份 ydoc + awareness（用于去重，避免同一份绑两次） */
  let boundDoc: Y.Doc | null = null;
  let boundAw: Awareness | null = null;

  /**
   * 把 collab 绑到**当前**的 ydoc/awareness（已绑过同一份就跳过）。返回是否发生了绑定。
   *
   * ⚠️ 必须读**当前值**，不能用闭包捕获的旧值：树内切换文档时，编辑器会在新文档的
   *    `ydoc` 被创建**之前**就挂载完（实测 t=22ms 挂载 / t=24ms 才 new Y.Doc()），
   *    闭包里的值那时是 null。
   */
  function bindCurrent(): boolean {
    if (!crepe || !collabService || !ydoc || !awareness) return false;
    if (boundDoc === ydoc && boundAw === awareness) return false;
    bindCollab(ydoc, awareness);
    boundDoc = ydoc;
    boundAw = awareness;
    return true;
  }

  async function uploadImage(file: File): Promise<string> {
    if (!onImageUpload) throw new Error('图片上传未配置');
    const res = await onImageUpload(file);
    if (!res) throw new Error('图片上传被取消');
    return res.url;
  }

  /** markdown 链接文本转义 */
  function escapeLabel(s: string): string {
    return s.replace(/[[\]\\]/g, '\\$&');
  }

  /**
   * 附件卡片：用 ProseMirror 的 Decoration 给「附件链接」的文字套一层带类型的 span，
   * CSS 据此渲染成卡片（类型徽章 + 文件名）。
   *
   * 为什么需要 JS 这一步：CSS 读不到链接文字里的扩展名，没法按类型给徽章。
   *
   * ⚠️⚠️ 为什么**不能**直接往 DOM 写属性（第一版就是这么写的，踩了大坑）：
   *   ProseMirror 自己用 MutationObserver 观察编辑区。外部写入 `data-wiki-att` 会被它
   *   当成变更处理、**重建那个 <a>**（属性随之丢失）→ 我们再写 → 双方无限乒乓。
   *   实测：两个观察者各跑到约 2000 次回调后，**渲染进程彻底无响应** ——
   *   `Runtime` / `Debugger` 域全部超时，只剩 browser 侧的 `Page` 域能通，页面看起来就是卡死。
   *   （幂等保护救不了：属性每次都被 PM 抹回 null，所以永远「值变了」。）
   *   Decoration 由 PM 在渲染时自己套用，不存在这种对抗。
   *
   * 另外 Decoration 只影响视图，不进文档模型 —— 协同的 markdown 镜像不受影响。
   */
  type AttachmentRange = { from: number; to: number; kind: PreviewKind };

  /**
   * 找出正文里所有「附件链接」的区间。
   *
   * ⚠️ 这个扫描是**唯一判据出口**：装饰层（上色）和键盘删除（当整体删）都走它，
   *    否则「什么算附件卡片」会有两套标准，迟早漂移。
   */
  function attachmentRanges(doc: EditorState['doc']): AttachmentRange[] {
    const out: AttachmentRange[] = [];
    doc.descendants((node, pos) => {
      if (!node.isText || !node.text) return;
      const link = node.marks.find((m) => m.type.name === 'link');
      if (!link) return;
      const info = attachmentLinkOf(String(link.attrs.href ?? ''), node.text);
      if (!info) return;
      out.push({ from: pos, to: pos + node.nodeSize, kind: info.kind });
    });
    return out;
  }

  /** 「只含一条链接、且那条是音/视频附件」的段落 —— 给它就地渲染播放器。 */
  type MediaParagraph = {
    url: string;
    name: string;
    kind: 'audio' | 'video';
    paraFrom: number;
    paraTo: number;
  };

  /**
   * 找出**只含一条链接、且那条是音/视频附件**的段落 —— 给它就地渲染一个播放器。
   *
   * 判据为什么是「段落里恰好一条链接」而不是「整段就是这条链接」：
   *   用户点进这一行敲个字（补个说明、改个文件名）后，段落就不再是「纯链接」了 ——
   *   按「整段」判的话播放器会**突然消失**，很吓人。放宽成「只含这一条链接」后，
   *   补字时播放器仍在；而正文里夹着**多条**链接的句子照样跳过，不会在句子中间插播放器。
   *
   * 为什么这样做是安全的：媒体在文档里存的就是普通 markdown 链接 `[名](url)`，
   * markdown / CRDT 真源 / 后端派生（列表预览、搜索、版本快照）/ 导出 / agent 读到的
   * **一个字都不改** —— 播放器只是 Decoration 画出来的视图层，Decoration 不进文档模型。
   */
  function mediaParagraphs(doc: EditorState['doc']): MediaParagraph[] {
    const out: MediaParagraph[] = [];
    doc.descendants((node, pos) => {
      if (!node.isTextblock || node.type.name !== 'paragraph') return;
      const links: { text: string; href: string }[] = [];
      node.forEach((child) => {
        if (!child.isText) return;
        const link = child.marks.find((m) => m.type.name === 'link');
        if (!link) return;
        links.push({ text: child.text ?? '', href: String(link.attrs.href ?? '') });
      });
      if (links.length !== 1) return;
      const info = attachmentLinkOf(links[0].href, links[0].text);
      if (!info || (info.kind !== 'audio' && info.kind !== 'video')) return;
      out.push({ url: info.url, name: info.name, kind: info.kind, paraFrom: pos, paraTo: pos + node.nodeSize });
    });
    return out;
  }

  let mediaWidths: Y.Map<number> | null = null;
  let mediaWidthsObserver: (() => void) | null = null;

  /** 当前文档里「音/视频链接」的 URL 集合 —— 给链接浮层打标用（见 markMediaLinkPopups）。 */
  const mediaUrlSet = new Set<string>();
  /** 观察链接浮层的 `data-show` / `href`，浮层一显形就给它打标（浮层没有可挂钩的回调）。 */
  let tipMarkObserver: MutationObserver | null = null;

  /**
   * 装饰插件手里那个 EditorView —— 「删除媒体」要拿它派发事务。
   *
   * 为什么要绕这一道：`mediaPlayerDom()` / `mediaDeleteButton()` 是在 Decoration 的回调里
   * 被调用的，那里**没有** EditorView（只有文档位置和段落信息）。而 `Plugin.spec.view(view)`
   * 拿到的第一个参数就是 EditorView ⇒ 在这里存一份，模块级共用。
   * ⚠️ 销毁时要清掉（`destroy` 钩子），否则会吊着一个已经死掉的 view。
   */
  let decorationView: EditorView | null = null;

  /// agent 编辑定位的临时高亮计时器（重复定位先清掉前一次，别让旧定时器把新高亮抹掉）。
  let flashTimer: ReturnType<typeof setTimeout> | null = null;

  /** 绑定到某份文档的宽度地图（切文档时重绑，旧的那份先解绑）。 */
  function bindMediaWidths(doc: Y.Doc) {
    detachMediaWidths();
    const map = doc.getMap<number>(MEDIA_WIDTH_ROOT);
    mediaWidths = map;
    // 远端改了宽度 → 就地套到对应播放器上。只改 DOM、不重建 widget ⇒ 正在播放的视频不会被重置。
    mediaWidthsObserver = () => applyStoredWidths();
    map.observe(mediaWidthsObserver);
  }

  function detachMediaWidths() {
    if (mediaWidths && mediaWidthsObserver) mediaWidths.unobserve(mediaWidthsObserver);
    mediaWidths = null;
    mediaWidthsObserver = null;
  }

  /**
   * 记下「当前文档里有哪些音/视频链接」—— 给浮层打标时要用。
   *
   * ⚠️ 类型**不能**从浮层自己的 DOM 里读：浮层显示的是**链接地址本身**
   *    （`PreviewLink` 渲染 `src.value`，即 `mark.attrs.href`），不是文件名 ——
   *    站内附件地址是 UUID，`.link-display` 的文字是 `…/content`，`extOf()` 取不到扩展名
   *    ⇒ `attachmentLinkOf()` 只能判成 `unsupported`。所以类型只能从文档这边拿。
   */
  function syncMediaUrls(doc: EditorState['doc']) {
    const next = mediaParagraphs(doc).map((m) => m.url);
    mediaUrlSet.clear();
    for (const u of next) mediaUrlSet.add(u);
    // 换文档后立刻按新集合重算一遍标记，免得留着上一篇的旧标记（下一次 DOM 变化也会兜住，但别等）。
    markMediaLinkPopups();
  }

  /** 两个 href 是不是同一条链接（文档里可能存的是绝对地址，归一成 path+search+hash 再比）。 */
  function sameHref(a: string, b: string): boolean {
    if (a === b) return true;
    const norm = (v: string) => {
      try {
        const u = new URL(v, location.origin);
        return u.pathname + u.search + u.hash;
      } catch {
        return v;
      }
    };
    return norm(a) === norm(b);
  }

  /**
   * 给「属于音/视频链接的链接浮层」打一个标记，CSS 据此**无条件**把它藏掉。
   *
   * 为什么不能只靠 `:has(p.wiki-media-caption:hover)`：那条判据要求「鼠标此刻正压在说明行上」，
   * 而浮层是插件在 `mousemove` 之后 50ms 才显示的（`handleDOMEvents.mousemove` →
   * `shouldShowPreviewWhenHover`）—— 两者**不是同一时刻的同一个条件**。
   * 于是只要鼠标在「浮层已 data-show=true」之后离开说明行（滚轮、挪到播放器、窗口失焦…），
   * `:hover` 就变假，浮层立刻露出来。判据挂在**浮层自己身上**就没有这个时间差。
   *
   * 为什么不去拦 `mousemove`：那会改事件流，播放器原生控件、拖宽把手都可能被误伤；
   * 而且 `handleDOMEvents` 是「先注册者先赢」（`someProp` 取第一个真值），挂在 Crepe 之后根本抢不到。
   * 这里只写一个 `data-` 属性：不动文档、不动事件，纯视图层。
   */
  function markMediaLinkPopups() {
    const scope = hostEl?.querySelector('.milkdown');
    if (!scope) return;
    scope.querySelectorAll<HTMLElement>('.milkdown-link-preview').forEach((tip) => {
      const raw = tip.querySelector('.link-display')?.getAttribute('href') ?? '';
      let isMedia = false;
      if (raw) {
        for (const u of mediaUrlSet) {
          if (sameHref(u, raw)) {
            isMedia = true;
            break;
          }
        }
      }
      if (isMedia) {
        if (tip.dataset.wikiMediaLink !== '1') tip.dataset.wikiMediaLink = '1';
      } else if (tip.dataset.wikiMediaLink) {
        delete tip.dataset.wikiMediaLink;
      }
    });
  }

  /** 文档里记的宽度（px）；没记过 → null（走 CSS 默认值）。 */
  function storedWidth(url: string): number | null {
    const v = mediaWidths?.get(url);
    return typeof v === 'number' && v > 0 ? v : null;
  }

  /**
   * 把宽度套到播放器元素上。**幂等**：值没变就不碰 DOM。
   *
   * 显式定宽后不再吃 CSS 的 `max-height: 60vh` —— 竖长视频被限高之后，再加宽只会
   * 左右留黑边、画面本身并不变大（用户拖宽却「看起来没反应」）。定宽即由用户自己掌握
   * 高度上限；横向仍有 `max-width: 100%` 兜住，不会超出正文列。
   */
  function applyStoredWidth(el: HTMLElement, url: string) {
    const w = storedWidth(url);
    const px = w == null ? '' : `${Math.round(w)}px`;
    if (el.style.width === px) return;
    el.style.width = px;
    el.style.maxWidth = px ? '100%' : '';
    el.style.maxHeight = px ? 'none' : '';
  }

  /** 把当前文档里记的宽度同步到**所有**播放器（幂等，可随时重复调）。 */
  function applyStoredWidths() {
    const scope = hostEl?.querySelector('.ProseMirror');
    if (!scope) return;
    scope.querySelectorAll<HTMLElement>('.wiki-media-player').forEach((wrap) => {
      const url = wrap.dataset.wikiMediaUrl;
      const el = wrap.querySelector<HTMLElement>('audio, video');
      if (url && el) applyStoredWidth(el, url);
    });
  }

  /** 把宽度写进协同文档（provider 自动广播 + 后端整份 crdt_state 落库 ⇒ 刷新/换人打开都还在）。 */
  function writeStoredWidth(url: string, width: number) {
    const map = mediaWidths;
    if (!map || readonly) return;
    const w = Math.round(width);
    if (map.get(url) === w) return;
    map.doc?.transact(() => map.set(url, w), MEDIA_WIDTH_ROOT);
  }

  /**
   * 就地播放器的 DOM。
   *
   * ★ 必须带 `spec.key`（在调用处传）：PM 靠 `WidgetType.eq` 判断「还是同一个 widget」，
   *   有 key 就直接复用**同一个 DOM 元素** ⇒ 装饰层重算、甚至 widget 位置平移时，
   *   正在播放的 <audio>/<video> 不会被重建、播放不中断。
   *   实测（最小 ProseMirror 探针，8/8）：带 key 的 widget 在「末尾编辑 / 只改选区 /
   *   开头编辑导致位置 +1」三种情况下都保住同一元素；不带 key 的对照第一次编辑就被重建、
   *   播放归零（paused=true, currentTime=0）。
   *
   * ★ `stopEvent` 返回 true：播放器上的点击 / 拖进度条完全交给原生控件，PM 不插手。
   *
   * ★ 直连 URL（不走 fetch→blob）：后端对 wiki 文件发 `Content-Disposition: attachment`，
   *   但那只约束**导航类**加载、不约束子资源 ⇒ 媒体元素可边下边播；blob 反而要整文件进内存。
   *
   * ★ 结构：wrap(.wiki-media-player) > <audio|video> + 拖宽窄把手。
   *   媒体靠 `margin: 0 auto` 居中（图片块也是这么居中的）；把手绝对定位在媒体正下方居中。
   */
  function mediaPlayerDom(m: MediaParagraph): HTMLElement {
    const wrap = document.createElement('div');
    wrap.className = 'wiki-media-player';
    wrap.dataset.wikiMedia = m.kind;
    // 反查用：applyStoredWidths() 靠它把 DOM 里的播放器对回「文档里是哪条链接」。
    // PM 可能跨文档复用同一个 widget DOM（复用判据是 spec.key），所以这个对应关系必须挂在 DOM 上。
    wrap.dataset.wikiMediaUrl = m.url;
    const el = document.createElement(m.kind === 'audio' ? 'audio' : 'video');
    el.controls = true;
    el.preload = 'metadata';
    el.src = m.url;
    if (m.kind === 'video') el.setAttribute('playsinline', '');
    else el.setAttribute('aria-label', m.name);
    applyStoredWidth(el, m.url);
    wrap.appendChild(el);
    wrap.appendChild(mediaResizeHandle(el, m));
    // 删除入口只给视频：音频那条只有 36px 高，右上角盖一个 ✕ 会压住原生控件的 ⋮ 菜单。
    if (m.kind === 'video') wrap.appendChild(mediaDeleteButton(el, m));
    return wrap;
  }

  /**
   * 媒体播放器的「拖宽窄」把手 —— 对应图片块的 `.image-resize-handle`。
   *
   * ⚠️ 宽度**只写在 DOM 上**（`el.style.width`），**不落文档**：媒体在文档里是一条链接，
   *    没有属性可以放宽度（图片能记住是因为它是个带 `ratio` 属性的 `image-block` 节点）。
   *    ⇒ 拖完刷新会回默认宽度。要「记住」得另存一份状态（在协同文档里开个 map），另议。
   *
   * 把手在媒体正下方居中 ⇒ 拖 dx 时左右两边对称变化，所以宽度按 2×dx 算。
   * 为什么不用再 stopPropagation：把手在 widget 内部，而 widget 的 `stopEvent: () => true`
   * 已经让 ProseMirror 完全忽略这里的所有指针事件（原生播放控件也是靠这条才能用）。
   */
  function mediaResizeHandle(el: HTMLElement, m: MediaParagraph): HTMLElement {
    const handle = document.createElement('div');
    handle.className = 'wiki-media-resize';
    handle.setAttribute('role', 'separator');
    handle.setAttribute('aria-label', '拖动调整大小');
    handle.addEventListener('pointerdown', (e) => {
      if (readonly) return;
      e.preventDefault();
      const startX = e.clientX;
      const startW = el.getBoundingClientRect().width;
      // 能拖到的最宽 = 播放器那一行的可用宽度（.wiki-media-player 被 CSS 限制为 max-width:100%）
      const avail = el.parentElement?.getBoundingClientRect().width ?? startW;
      handle.setPointerCapture(e.pointerId);
      const onMove = (ev: PointerEvent) => {
        const w = Math.max(160, Math.min(avail, startW + (ev.clientX - startX) * 2));
        el.style.width = `${Math.round(w)}px`;
        // 默认上限是 min(760px, 100%)，拖宽时放开到 100% 才可能超过 760；
        // 同时放开 60vh 限高（理由见 applyStoredWidth）—— 拖动过程中就要看到真实变化。
        el.style.maxWidth = '100%';
        el.style.maxHeight = 'none';
      };
      const onUp = () => {
        handle.removeEventListener('pointermove', onMove);
        handle.removeEventListener('pointerup', onUp);
        handle.removeEventListener('pointercancel', onUp);
        // 松手才写文档：拖动过程只改 DOM，免得每移动一像素就往 CRDT 里塞一条记录。
        writeStoredWidth(m.url, el.getBoundingClientRect().width);
      };
      handle.addEventListener('pointermove', onMove);
      handle.addEventListener('pointerup', onUp);
      handle.addEventListener('pointercancel', onUp);
    });
    return handle;
  }

  /**
   * 删掉「整段媒体」—— 播放器右上角那个 ✕ 用它。
   *
   * 为什么按 url 反查、而不是把文档位置烧进按钮：按钮是在 `mediaPlayerDom()` 里造的，
   * 那一刻手上没有 EditorView；而且 widget DOM 会被 PM **跨文档复用**（复用判据是
   * `spec.key = wiki-media:{url}`），烧进去的位置迟早会漂。按 url 反查 = 每次都从
   * **当前**文档重新算一遍，永远对。
   *
   * 删的是**整个段落**（播放器 + 那行文件名说明），与 Backspace 删附件卡片的行为一致；
   * 走普通事务 ⇒ ySync 会把它转成 Yjs 更新广播出去，Cmd+Z 可撤销。
   */
  function deleteMedia(view: EditorView, url: string): boolean {
    const m = mediaParagraphs(view.state.doc).find((p) => p.url === url);
    if (!m) return false;
    view.dispatch(view.state.tr.delete(m.paraFrom, m.paraTo));
    view.focus();
    return true;
  }

  /**
   * 播放器右上角的「✕ 删除」。
   *
   * ⚠️ 位置必须**量出来**，不能直接用 CSS 贴在 wrapper 的右上角：`.wiki-media-player`
   *    是占满整行的块，而视频靠 `margin: 0 auto` 居中、宽度是 `min(760px, 100%)`
   *    （竖长视频还会被 `max-height: 60vh` 再压窄）⇒ 窄视频两侧会留下大片空白，
   *    ✕ 贴 wrapper 角会飘到离视频很远的地方。量一次 rect 就贴住了，
   *    而且对任何宽度（含用户拖过的自定义宽度）都对。
   *
   * 显隐交给 CSS（悬停才显形，同拖宽把手）；这里只管位置与点击。
   */
  function mediaDeleteButton(el: HTMLElement, m: MediaParagraph): HTMLElement {
    const btn = document.createElement('button');
    btn.type = 'button';
    btn.className = 'wiki-media-del';
    btn.title = '删除媒体';
    btn.setAttribute('aria-label', '删除媒体');
    // 原生 DOM 构建（非 Svelte 组件上下文），内联与 Icon name="x" 相同的 SVG 路径。
    btn.innerHTML =
      '<svg width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M18 6 6 18M6 6l12 12"/></svg>';

    let lastTop = '';
    let lastLeft = '';
    const place = () => {
      const wrap = btn.parentElement;
      if (!wrap) return;
      const w = wrap.getBoundingClientRect();
      const r = el.getBoundingClientRect();
      // 元数据还没到 ⇒ 视频尺寸是 0，量出来会落在左上角。先不贴，等下一次 pointer 事件。
      if (!r.width) return;
      const bw = btn.offsetWidth || 24;
      const top = `${Math.round(r.top - w.top + 6)}px`;
      const left = `${Math.round(r.right - w.left - 6 - bw)}px`;
      // 只在真的变了才写：pointermove 很密，无脑写 style 会反复打断布局。
      if (top !== lastTop) { btn.style.top = top; lastTop = top; }
      if (left !== lastLeft) { btn.style.left = left; lastLeft = left; }
    };

    const wrap = el.parentElement;
    // pointerenter 覆盖「刚移进来」这一帧（同帧写 style ⇒ 不会闪到错位置）；
    // pointermove 兜住「悬停期间拖把手改了宽度」—— 位置跟着走。
    wrap?.addEventListener('pointerenter', place);
    wrap?.addEventListener('pointermove', place);

    btn.addEventListener('click', (e) => {
      e.preventDefault();
      e.stopPropagation();
      if (readonly) return;
      const view = decorationView;
      if (!view) return;
      if (!deleteMedia(view, m.url)) toast.error('没找到这条媒体，可能已被删除');
    });
    return btn;
  }

  // ---------- 任务引用**只认** `[KEY 标题](/tasks/<key>)` 链接 ----------
  // ⚠️⚠️ 2026-10-09 改口径（用户明确）：**正文裸写 key（如 `ALT6-12`）不算任务引用、不点亮**。
  //    这里原来有一层「裸文本 key → chip」的 Decoration（`TASK_REF_RE`），已整段删除 ——
  //    它会把 `COVID-19`、`UTF-8` 这类普通词也点亮，而用户从没要求过裸文本高亮。
  //    任务引用**只能**由 `@` 浮层选中任务生成，落成标准链接（见下方 `taskLinkDecoration`）。
  //    后端 `wiki/service.rs::extract_references` 已同步改成只扫 `](/tasks/<key>)`（不再扫裸文本）。

  // ---------- 文档内 @人 ----------
  // 存法：**复用标准链接语法** `[@张三](/users/<uuid>)`，**不新增自定义节点**。
  // 理由：自定义节点要同时处理 markdown 序列化、Yjs 协同、导出 .md、搜索四处，而链接语法
  // 天然全通（和「插入文档链接」同一套）。视觉上用 Decoration 画成 chip，不进文档模型。
  // ⚠️ 用 `/users/<uuid>` 而不是 `/@<uuid>`：前者是个真实路径，万一渲染层出问题、被当普通
  //    链接点开，也只是 404，不会把整段文本解析坏。
  const MENTION_HREF_RE = /^\/users\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  /** 是不是 @人 生成的链接。 */
  function isMentionHref(href: string): boolean {
    try {
      const url = new URL(href, window.location.origin);
      return url.origin === window.location.origin && MENTION_HREF_RE.test(url.pathname);
    } catch {
      return false;
    }
  }

  // ---------- 站内文档链接（`/wiki/<uuid>`）：判断 + 视觉 ----------
  const DOC_LINK_RE = /^\/wiki\/[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i;
  /** 只认我们自己 `insertDocLink` 写进去的那种站内文档链接。
   *  ⚠️ `/p/<id>`（公开分享）与 `/manual/<slug>`（手册）**不算** —— 前者本来就是给没登录的人
   *     看的地址、后者是另一套多页出口，都不该被拦。href 可能是相对路径也可能是绝对 URL
   *     ⇒ 统一用 `URL` 解析后比 pathname。 */
  function isDocLinkHref(href: string): boolean {
    try {
      const url = new URL(href, window.location.origin);
      return url.origin === window.location.origin && DOC_LINK_RE.test(url.pathname);
    } catch {
      return false;
    }
  }

  // ---------- 文档内**引用任务**（docs/20 P0）：`/tasks/<key>` 链接 → 行内任务 chip ----------
  // 存法：标准 markdown 链接 `[任务Key 标题](/tasks/<key>)`（`insertTaskLink` 写入），
  // 不新增自定义节点 ⇒ 序列化/协同/导出全走标准链接。视觉上用 Decoration 把链接文字画成
  // **行内 chip**（与文档链接 chip 同为行内、配色不同），点击经宿主 `onTaskRef` 跳任务详情。
  // ⚠️⚠️ 这是任务引用的**唯一**识别口径 —— **裸文本 key（`ALT6-12`）不算引用、不点亮**
  //    （2026-10-09 改口径，用户明确；裸文本那层 Decoration 已删除，见上方注释）。
  // ⚠️ 前缀上限 **32**，且**允许短横线**（`project_key` 本身可以含 `-`，如 `MY-PROJ` ⇒
  //    `MY-PROJ-12`）。贪心 + `$` 锚点保证切在**最后**一个 `-数字` 上。
  const TASK_LINK_RE = /^\/tasks\/([A-Z0-9-]{1,32}-\d{1,6})$/i;
  function isTaskLinkHref(href: string): { key: string } | null {
    try {
      const url = new URL(href, window.location.origin);
      if (url.origin !== window.location.origin) return null;
      const m = TASK_LINK_RE.exec(url.pathname);
      return m ? { key: m[1] } : null;
    } catch {
      return null;
    }
  }

  // ---------- 内部 chip 的「区间」判据（供整块删除用） ----------
  /**
   * 找出正文里所有**内部 chip**的区间 —— `@人`（`/users/`）、文档链接（`/wiki/`）、
   * 任务引用（`/tasks/`）。
   *
   * ⚠️ 这是「什么算 chip」的**唯一判据出口**：整块删除只走它，避免和上面三个装饰层
   *    （`mentionDecoration` / `docLinkDecoration` / `taskLinkDecoration`）出现两套标准。
   *    判据直接复用那三个 `isXxxHref` —— 它们各自也是装饰层的唯一出口。
   * ⚠️ **只管内部链接**：外网链接（`https://…`）仍是普通文本，逐字符删是用户预期，
   *    不要顺手把它也拦成整体删。
   */
  type ChipRange = { from: number; to: number };

  function chipRanges(doc: EditorState['doc']): ChipRange[] {
    const out: ChipRange[] = [];
    doc.descendants((node, pos) => {
      if (!node.isText || !node.text) return;
      const link = node.marks.find((m) => m.type.name === 'link');
      if (!link) return;
      const href = String(link.attrs.href ?? '');
      if (!isMentionHref(href) && !isDocLinkHref(href) && !isTaskLinkHref(href)) return;
      out.push({ from: pos, to: pos + node.nodeSize });
    });
    return out;
  }

  const taskLinkDecoration = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-tasklink-decoration'),
    props: {
      decorations(state) {
        const decos: Decoration[] = [];
        state.doc.descendants((node, pos) => {
          if (!node.isText) return;
          const link = node.marks.find((m) => m.type.name === 'link');
          if (!link) return;
          const hit = isTaskLinkHref(String(link.attrs.href ?? ''));
          if (!hit) return;
          decos.push(Decoration.inline(pos, pos + node.nodeSize, { class: 'wiki-tasklink' }));
        });
        return DecorationSet.create(state.doc, decos);
      }
    }
  }));

  /// 「agent 刚编辑的位置」临时高亮（`revealText` 写、2.6 秒后清）。位置随事务映射，
  /// 期间有人继续编辑也不会标到错的地方；超出文档长度就自动消失。只在视图层，不进文档模型。
  type AgentFlash = { from: number; to: number } | null;
  const agentFlashKey = new PluginKey<AgentFlash>('wiki-agent-flash');
  const agentFlash = prosePlugin(() => new Plugin<AgentFlash>({
    key: agentFlashKey,
    state: {
      init: () => null,
      apply(tr, value) {
        const next = tr.getMeta(agentFlashKey) as AgentFlash | undefined;
        if (next !== undefined) return next;
        if (!value) return null;
        const from = tr.mapping.map(value.from);
        const to = tr.mapping.map(value.to);
        return to > from ? { from, to } : null;
      }
    },
    props: {
      decorations(state) {
        const v = agentFlashKey.getState(state);
        if (!v) return null;
        return DecorationSet.create(state.doc, [Decoration.inline(v.from, v.to, { class: 'wiki-agent-flash' })]);
      }
    }
  }));

  /** 把文档链接画成「卡片」的样子（用户 2026-10-08 要的「文档卡片」）。
   *  ⚠️ **只加 class，不进文档模型** —— 底层仍是标准 markdown 链接 `[标题](/wiki/<id>)`，
   *     所以导出 .md / 全文搜索 / 反向链接全都不受影响。这正是当初决定**不**做自定义节点的前提：
   *     视觉可以随便加，数据形状一个字节都不动。 */
  const docLinkDecoration = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-doclink-decoration'),
    props: {
      decorations(state) {
        const decos: Decoration[] = [];
        state.doc.descendants((node, pos) => {
          if (!node.isText) return;
          const link = node.marks.find((m) => m.type.name === 'link');
          if (!link || !isDocLinkHref(String(link.attrs.href ?? ''))) return;
          decos.push(Decoration.inline(pos, pos + node.nodeSize, { class: 'wiki-doclink' }));
        });
        return DecorationSet.create(state.doc, decos);
      }
    }
  }));

  /** 批注区间末尾的对话气泡 icon(widget decoration),半透明背景、略上浮,点击打开查看浮层。 */
  const ANNOT_BUBBLE_ICON = '<svg width="13" height="13" viewBox="0 0 16 16" fill="currentColor" aria-hidden="true"><path d="M2 2.5A1.5 1.5 0 0 1 3.5 1h9A1.5 1.5 0 0 1 14 2.5v7a1.5 1.5 0 0 1-1.5 1.5H6.4l-3.1 2.6a.5.5 0 0 1-.8-.4V2.5z"/></svg>';

  // ---------- 行内批注:区间末尾 icon 入口 + 点击查看 ----------
  const annotationDecoration = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-annotation-decoration'),
    props: {
      // 不给已批注文本画**常驻**高亮/删除线(用户 2026-10-18:平时只要一个入口 icon),
      // 但两种浮层打开期间要把对应区间画出来(同一个「选中态」颜色):
      //  ① 输入浮层:焦点进 textarea 后原生选区会消失,用户需要持续看到自己在批注哪段文本;
      //  ② 查看浮层:浮层里不再引用原文(2026-10-18 用户要求),正文高亮是浮层指向哪段文本的唯一线索。
      decorations(state) {
        const decos: Decoration[] = [];
        const pending = annotComposer;
        if (pending) {
          const docLen = state.doc.content.size;
          const from = Math.min(pending.from, docLen);
          const to = Math.min(pending.to, docLen);
          if (from < to) decos.push(Decoration.inline(from, to, { class: 'wiki-annot-pending' }));
        }
        const viewing = annotView;
        if (viewing) {
          const a = currentAnnotations.value.find((x) => x.id === viewing.id);
          const hit = a ? locateAnnotation(state.doc, a) : null;
          if (hit) decos.push(Decoration.inline(hit.from, hit.to, { class: 'wiki-annot-viewing' }));
        }
        for (const a of currentAnnotations.value) {
          const hit = locateAnnotation(state.doc, a);
          if (!hit) continue;
          decos.push(Decoration.widget(hit.to, () => {
            const el = document.createElement('span');
            el.className = a.resolved_at ? 'wiki-annot-icon resolved' : 'wiki-annot-icon';
            el.setAttribute('data-annot-id', a.id);
            el.title = '查看批注';
            el.innerHTML = ANNOT_BUBBLE_ICON;
            return el;
          // key 编入 resolved 状态:PM 按 key 判等复用 widget DOM,key 不变 class 不会刷新(解决后 icon 不变绿的坑)
          }, { side: 1, key: `annot-icon-${a.id}-${a.resolved_at ? 1 : 0}` }));
        }
        return DecorationSet.create(state.doc, decos);
      },
      // 点击批注 icon → 上方打开查看浮层;再点同一个 icon 收起(返回 true 让 PM 不处理点击,光标不乱跳)
      handleClick(view, _pos, event) {
        const target = (event.target as HTMLElement | null)?.closest?.('[data-annot-id]');
        if (!target) return false;
        const id = target.getAttribute('data-annot-id');
        if (!id) return false;
        const a = currentAnnotations.value.find((x) => x.id === id);
        if (!a) return false;
        const hit = locateAnnotation(view.state.doc, a);
        if (!hit) return false;
        if (annotView?.id === id) {
          annotView = null;
          return true;
        }
        const { x, y } = popupPosAbove(view, hit.from, hit.to);
        annotComposer = null;
        annotView = { id, x, y };
        return true;
      }
    }
  }));

  // ⚠️ 不能在插件闭包里直接读 prop —— 插件只在挂载时创建一次，之后 prop 变化不会被捕获
  //    （和 `$props()` 解构出来的变量在非响应式上下文里读到旧值是同一类问题）。用可变引用兜住。
  let mentionEmit: ((state: MentionPopupState | null) => void) | null = null;
  $effect(() => {
    const cb = onMentionState;
    mentionEmit = cb ? (state: MentionPopupState | null) => cb(state) : null;
  });

  /** 查询词最长多少字符之后就不再当「在选人」了。 */
  const MENTION_MAX_QUERY = 32;

  /**
   * 从光标往回找那个「还没被消费掉」的 `@` —— 也就是 `@人` 的查询区间。
   *
   * 返回 `null` = 当前不在选人状态（浮层该关）。要返回 null 的情况：
   *  ① 有选区（不是折叠光标）；② 不在文本块里 / 在代码块里；
   *  ③ 光标本身带 `code` 或 `link` mark；④ `@` 后面出现了空白字符。
   *
   * ⚠️⚠️ **必须把 `link` mark 排掉**：`insertMention` 插进去的 chip 正文就是 `@名字`，
   *   它自己以 `@` 开头、且带 link mark。不排掉的话选完人浮层会**立刻自己再弹一次**
   *   （光标正好落在 `@名字` 后面，往回找又能找到那个 `@`）。
   */
  function mentionQueryAt(state: EditorState): { from: number; to: number; query: string } | null {
    const sel = state.selection;
    if (!sel.empty) return null;
    // ⚠️⚠️ 变量名**不能**叫 `$from` —— Svelte 的 `$` 前缀是保留的（`dollar_prefix_invalid`），
    //   `svelte-check` 会报 `The $ prefix is reserved`，dev 直接白屏。
    //   （这条我自己刚踩过第二次，见技能 projecty-wiki-editor-integration §5.13。）
    const cursor = sel.$from;
    if (!cursor.parent.isTextblock || cursor.parent.type.name === 'code_block') return null;
    const blocked = (marks: readonly { type: { name: string } }[]) =>
      marks.some((m) => m.type.name === 'code' || m.type.name === 'link');
    if (blocked(cursor.marks())) return null;
    // 只在本父节点内取文本（blockSeparator 传 undefined 就不会跨块）。
    const before = cursor.parent.textBetween(0, cursor.parentOffset, undefined, '\ufffc');
    const at = before.lastIndexOf('@');
    if (at < 0) return null;
    const query = before.slice(at + 1);
    if (/[\s\u00a0]/.test(query) || query.length > MENTION_MAX_QUERY) return null;
    // `foo@bar.com` 这种邮箱不弹。⚠️ 判据只看 `@` **后面**那段的形状，**不看前一个字符** ——
    // 看前一个字符会误杀两种正当用法：「打英文单词后立刻 @ 人」（`see@鲍磊`，前面是 `e`）
    // 和「句号后接 @」（`完毕.@张三`，前面是 `.`）。
    // 人的名字里不会出现「点号 + 2 位以上纯字母后缀」，邮箱会。
    if (/^[A-Za-z0-9._%+-]*\.[A-Za-z]{2,}/.test(query)) return null;
    const atPos = cursor.start() + at;
    // 那个 `@` 自己就在链接里（= 已有的 chip）⇒ 不是新的提及。
    if (blocked(cursor.doc.resolve(Math.min(atPos + 1, cursor.doc.content.size)).marks())) return null;
    return { from: atPos, to: sel.from, query };
  }

  function emitMention(view: EditorView) {
    const cb = mentionEmit;
    if (!cb) return;
    const query = mentionQueryAt(view.state);
    if (!query) {
      cb(null);
      return;
    }
    try {
      const coords = view.coordsAtPos(query.from);
      cb({ ...query, left: coords.left, top: coords.top, bottom: coords.bottom });
    } catch {
      // 视口还没布局好 / 位置非法 —— 宁可不弹，也不要抛在 PM 的更新链里。
      cb(null);
    }
  }

  /**
   * `@人` 的**内联自动补全**：只管「现在该不该弹、弹在哪儿」，不渲染、不处理按键。
   *
   * ⚠️ **开浮层**不用 `handleTextInput` 抓 `@` —— 状态是从「文档 + 光标」**推导**出来的，
   *    所以 `@` 后面继续敲的字天然就是查询词（用户要的就是这个交互）。
   *    （下面那个 `handleTextInput` 只干一件事：光标陷在 chip 里时把 `@` 从 link 里救出来，
   *     见它自己的注释 —— 和「开浮层」无关，别误读成又走回抓 `@` 的老路。）
   *
   * ⚠️ 按键也**不放在 `props.handleKeyDown`**：ProseMirror 的 `someProp` 按插件注册顺序
   *    取第一个返回非 undefined 的，而我们的插件注册在 Crepe 自带插件**之后** ⇒
   *    在列表项里按 Enter（想确认人选）会先被列表插件吃掉、变成「新建列表项」。
   *    宿主改成在 `document` 捕获阶段挂 keydown（浮层开着时才挂），一定先于编辑器拿到键。
   */
  const mentionPopup = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-mention-popup'),

    props: {
      /**
       * 光标停在 chip **内部**时敲的 `@`，会继承 `link` mark ⇒ 被并进 chip 正文；而
       * `mentionQueryAt` 见 link 直接 `return null` ⇒ **浮层弹不出来**（用户 2026-10-09 报的
       * 「@ 被当作普通字符填进了 chip」）。
       *
       * 这里**显式不带任何 mark** 地插入这个 `@`：`replaceRangeWith` 与 `insertText` 不同，
       * **不继承插入点的 marks**（`insertMention` 的注释里也记了这条）。link 就此被切断 ⇒
       * `@` 是干净正文、浮层照常弹。
       * ⚠️ 只管 `@` 这一个字符，其余输入保持 PM 默认（在加粗里打字仍然加粗）。
       * ⚠️ 正常路径（光标在 chip **外**、或就是新起一个 `@`）压根不会走到这 —— chip 的 link
       *    mark 是 `inclusive: false`，边界处的 `cursor.marks()` 本就不含 link。
       */
      handleTextInput(view, from, to, text) {
        if (readonly || text !== '@') return false;
        if (from !== to) return false;
        const { state } = view;
        // ⚠️ 变量名**不能**叫 `$from` —— Svelte 的 `$` 前缀是保留的（`dollar_prefix_invalid`）。
        //    和上面 `mentionQueryAt` 踩的是同一条（见那里的注释）。
        const cursor = state.doc.resolve(from);
        if (!cursor.parent.isTextblock) return false;
        if (!cursor.marks().some((m) => m.type.name === 'link')) return false;
        view.dispatch(state.tr.replaceRangeWith(from, to, state.schema.text('@')).scrollIntoView());
        return true;
      }
    },

    view(editorView) {
      // 滚动 / 缩放之后 `coordsAtPos` 的旧值就过期了 ⇒ 重新上报一次，浮层跟着走。
      const resync = () => emitMention(editorView);
      const onBlur = () => mentionEmit?.(null);
      window.addEventListener('scroll', resync, true);
      window.addEventListener('resize', resync);
      editorView.dom.addEventListener('blur', onBlur);
      return {
        update(view, prev) {
          // ⚠️ 用**引用**比较而不是 `Node.eq`：PM 在文档没变时会复用同一个 doc 实例，
          //    而 `eq` 是结构比较 —— 每次按键都遍历全篇太贵。
          if (view.state.doc === prev.doc && view.state.selection.eq(prev.selection)) return;
          emitMention(view);
        },
        destroy() {
          window.removeEventListener('scroll', resync, true);
          window.removeEventListener('resize', resync);
          editorView.dom.removeEventListener('blur', onBlur);
        }
      };
    }
  }));

  const mentionDecoration = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-mention-decoration'),
    props: {
      decorations(state) {
        const decos: Decoration[] = [];
        state.doc.descendants((node, pos) => {
          if (!node.isText) return;
          const link = node.marks.find((m) => m.type.name === 'link');
          if (!link || !isMentionHref(String(link.attrs.href ?? ''))) return;
          decos.push(Decoration.inline(pos, pos + node.nodeSize, { class: 'wiki-mention' }));
        });
        return DecorationSet.create(state.doc, decos);
      }
    }
  }));

  const attachmentDecoration = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-attachment-decoration'),

    /**
     * 每次视图更新后，把「文档里记的宽度」重新对齐一遍（幂等，只在值真的不同时才碰 DOM）。
     *
     * 为什么非要有这一步：`Decoration.widget` 的复用判据是 `spec.key` 相同
     * （prosemirror-view `WidgetType.eq`），而我们的 key 是 `wiki-media:{url}` ——
     * 于是**换文档**时若两篇引用了同一个 URL，PM 会把上一篇的播放器 DOM 整个复用过来，
     * 连行内宽度一起带过去。这里在每帧更新后按**当前文档**的地图重新对齐。
     *
     * ⚠️ 这个 hook 只在**非首次**更新时被调用（prosemirror-view 里那条 `prevState` 为空的
     *    分支不调 `update`），所以初次渲染另靠 `mediaPlayerDom` 里读一次 —— 两边都留着。
     * ⚠️ 在这里写 widget 的 DOM 是安全的：`WidgetViewDesc.ignoreMutation` 对非 selection
     *    的变更一律返回 true，PM 的 DOMObserver 不会把它当成外部篡改
     *    （与「往 <a> 写属性会乒乓打死主线程」那条完全不是一回事）。
     */
    view(view) {
      // 首次渲染也要同步一次（`view().update` 在首帧不会被调用，见上面的注释）。
      decorationView = view;
      syncMediaUrls(view.state.doc);
      return {
        update: (v) => {
          decorationView = v;
          syncMediaUrls(v.state.doc);
          applyStoredWidths();
        },
        destroy: () => {
          decorationView = null;
        }
      };
    },

    props: {
      decorations(state) {
        const decos: Decoration[] = attachmentRanges(state.doc).map((r) =>
          Decoration.inline(r.from, r.to, { class: `wiki-att wiki-att-${r.kind}` })
        );
        for (const m of mediaParagraphs(state.doc)) {
          // 段落 → 降级成低调的文件名说明（样式见 .wiki-media-caption）
          decos.push(Decoration.node(m.paraFrom, m.paraTo, { class: 'wiki-media-caption' }));
          // 播放器放在段落**之前**的文档位置 ⇒ 该位置的父节点是块容器 ⇒ PM 渲染成块级 widget。
          // key 用 url：同一个附件在装饰层重算 / 位置平移时复用同一个 DOM（播放不中断）。
          decos.push(
            Decoration.widget(m.paraFrom, () => mediaPlayerDom(m), {
              key: `wiki-media:${m.url}`,
              side: -1,
              stopEvent: () => true
            })
          );
        }
        return DecorationSet.create(state.doc, decos);
      },

      /**
       * 附件卡片**当成一个整体删**：光标落在卡片内或紧邻它时，Backspace/Delete 一次删掉整条链接。
       *
       * 为什么不用 PM 默认的逐字符删：卡片在视觉上是「一个对象」，逐字符删会先露出半截文件名、
       * 徽章类型还可能中途跳变（`报告.pdf` 删成 `报告.pd` 时仍算附件、再删成 `报告.p` 就不是了），
       * 看着像坏掉。实测用户报的就是这个「中间态」。
       *
       * 只拦**不带修饰键**的 Backspace/Delete —— Cmd+Backspace（删到行首）、Shift+Delete 这类
       * 仍交给 PM 处理，免得把「删一大段」的意图缩成只删一个卡片。
       */
      handleKeyDown(view, event) {
        if (readonly) return false;
        const back = event.key === 'Backspace';
        const del = event.key === 'Delete';
        if (!back && !del) return false;
        if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false;
        const { state } = view;
        if (!state.selection.empty) return false;
        const pos = state.selection.from;
        // Backspace 删的是光标左边那个字符 ⇒ 该字符在 [from, to) 内即命中：from < pos <= to
        // Delete   删的是光标处那个字符     ⇒ pos >= from && pos < to
        const hit = attachmentRanges(state.doc).find((r) => (back ? pos > r.from && pos <= r.to : pos >= r.from && pos < r.to));
        if (!hit) return false;
        view.dispatch(state.tr.delete(hit.from, hit.to));
        return true;
      }
    }
  }));

  /**
   * 内部 chip（`@人` / 文档链接 / 任务引用）**当成一个整体删** —— 与附件卡片同款。
   *
   * 为什么必须要这一层（用户 2026-10-09 报的 bug）：chip 底层是**带 `link` mark 的普通文本**，
   * 于是
   *   ① 逐字符删会先露出「半截 chip」（`@鲍磊` → `@鲍` → `@`），看着像坏掉；
   *   ② 光标停进 chip 里时 `cursor.marks()` 带 `link` ⇒ 接着敲的 `@` 会**继承 link 被并进 chip**，
   *      而 `mentionQueryAt` 见 link 直接 `return null` ⇒ **@ 浮层再也弹不出来**（只能刷新页面）。
   * 整体删掉 ⇒ chip 不会停在「半截 / 空壳」状态，光标也不会留在 link 里。
   *
   * ⚠️ 与附件守卫**分成两个插件**是有意的：判据不同（`chipRanges` vs `attachmentRanges`）。
   *    顺序无所谓 —— `prosemirror-view` 的 `someProp` 是「`f(prop)` 为假就继续问下一个插件」，
   *    所以附件守卫返回 `false` 不会挡住这里。
   * ⚠️ 只拦**不带修饰键**的 Backspace/Delete（同附件守卫）：Cmd+Backspace（删到行首）这类
   *    意图不能被缩成「只删一个 chip」。
   */
  const chipDeleteGuard = prosePlugin(() => new Plugin({
    key: new PluginKey('wiki-chip-delete-guard'),
    props: {
      handleKeyDown(view, event) {
        if (readonly) return false;
        const back = event.key === 'Backspace';
        const del = event.key === 'Delete';
        if (!back && !del) return false;
        if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return false;
        const { state } = view;
        if (!state.selection.empty) return false;
        const pos = state.selection.from;
        // Backspace 删的是光标左边那个字符 ⇒ 该字符在 [from, to) 内即命中：from < pos <= to
        // Delete   删的是光标处那个字符     ⇒ pos >= from && pos < to
        const hit = chipRanges(state.doc).find((r) => (back ? pos > r.from && pos <= r.to : pos >= r.from && pos < r.to));
        if (!hit) return false;
        // 顺手把 link 从 storedMarks 里剔掉（保留加粗等其它 mark）—— 和 `insertDocLink` 同一手，
        // 免得删完之后光标还揣着 link、接着打的字又被并进「已经不存在的 chip」。
        const keep = state.doc.resolve(hit.from).marks().filter((m) => m.type.name !== 'link');
        view.dispatch(state.tr.delete(hit.from, hit.to).setStoredMarks(keep));
        return true;
      }
    }
  }));

  // ---------- 代码块语法高亮 (色值走 --code-hl-* CSS 变量, 随深浅主题切换; 与公开阅读页 hljs 色板统一) ----------
  // crepe 的 CodeMirror feature 接受 theme extension, 在 basicSetup 之后注入;
  // basicSetup 自带的高亮是 {fallback: true}, 此非 fallback 样式必定覆盖生效。
  // ⚠️ tag 覆盖要尽量穷举: 没被覆盖的 tag 会回落到 basicSetup 自带的浅色配色 (如深蓝的 #00c),
  //    深底上直接看不清 —— 用户 2026-10-14 截图实证 (shell 裸词 URL 几乎不可见)。
  // 色值写 'var(--code-hl-*)': StyleModule 原样写进 CSS, 使用时才解析变量 ⇒ 切主题即时生效。
  const codeBlockHighlight = HighlightStyle.define([
    { tag: [tags.comment, tags.blockComment, tags.lineComment, tags.docComment], color: 'var(--code-hl-comment)', fontStyle: 'italic' },
    { tag: [tags.keyword, tags.modifier, tags.controlKeyword, tags.moduleKeyword, tags.operatorKeyword, tags.definitionKeyword], color: 'var(--code-hl-keyword)' },
    { tag: [tags.string, tags.special(tags.string), tags.regexp, tags.escape, tags.character, tags.docString, tags.attributeValue], color: 'var(--code-hl-string)' },
    { tag: [tags.number, tags.integer, tags.float, tags.bool, tags.null, tags.atom, tags.unit, tags.literal], color: 'var(--code-hl-number)' },
    { tag: [tags.function(tags.variableName), tags.function(tags.propertyName)], color: 'var(--code-hl-fn)' },
    { tag: [tags.className, tags.typeName, tags.namespace, tags.macroName, tags.standard(tags.typeName), tags.standard(tags.variableName), tags.typeOperator], color: 'var(--code-hl-type)' },
    { tag: [tags.propertyName, tags.attributeName], color: 'var(--code-hl-prop)' },
    { tag: [tags.tagName, tags.heading], color: 'var(--code-hl-tag)' },
    { tag: [tags.definition(tags.variableName), tags.definition(tags.propertyName), tags.constant(tags.variableName)], color: 'var(--code-hl-def)' },
    { tag: [tags.variableName, tags.labelName, tags.name, tags.content, tags.self, tags.local(tags.variableName), tags.special(tags.variableName), tags.monospace], color: 'var(--code-hl-text)' },
    { tag: [tags.operator, tags.punctuation, tags.separator, tags.contentSeparator, tags.bracket], color: 'var(--code-hl-op)' },
    { tag: [tags.link, tags.url], color: 'var(--code-hl-link)', textDecoration: 'underline' },
    { tag: [tags.meta, tags.processingInstruction, tags.annotation, tags.documentMeta], color: 'var(--code-hl-meta)' },
    { tag: tags.quote, color: 'var(--code-hl-comment)', fontStyle: 'italic' },
    { tag: tags.emphasis, fontStyle: 'italic' },
    { tag: tags.strong, fontWeight: '600' },
    { tag: tags.strikethrough, textDecoration: 'line-through' },
    { tag: tags.deleted, color: 'var(--code-hl-deleted)' },
    { tag: tags.inserted, color: 'var(--code-hl-inserted)' },
    { tag: tags.changed, color: 'var(--code-hl-type)' },
    { tag: tags.invalid, color: 'var(--code-hl-deleted)' }
  ]);

  // ---------- Crepe 中文本地化 ----------
  // Milkdown 7.x 没有内置 zh-CN locale 包,所有用户可见字符串通过 featureConfigs 覆盖

  // / 菜单「Mermaid 图表」项的图标 (流程图小图标, 与 crepe 内置项同为 SVG 字符串)
  const mermaidSlashIcon =
    '<svg xmlns="http://www.w3.org/2000/svg" fill="none" viewBox="0 0 24 24" stroke-width="1.5" stroke="currentColor">' +
    '<rect x="7.5" y="2.5" width="9" height="5.5" rx="1.5"/>' +
    '<rect x="2.5" y="16" width="7.5" height="5.5" rx="1.5"/>' +
    '<rect x="14" y="16" width="7.5" height="5.5" rx="1.5"/>' +
    '<path stroke-linecap="round" d="M12 8v3.5m0 0H6.25V16M12 11.5h5.75V16"/></svg>';

  // slash「附件」项触发的隐藏文件选择器。Crepe 的 onRun 是同步的,选文件是异步的:
  // onRun 里先清掉 /附件 触发串,再 click 这个 input;选完由 onchange → insertFiles 插入。
  let slashFileInput: HTMLInputElement | null = null;

  // crepe buildMenu 钩子的 builder 结构 (只需用到的一小段; 真实类型是 GroupBuilder<SlashMenuItem>)
  type SlashMenuItem = { label: string; icon: string; onRun: (ctx: Ctx) => void };
  type SlashMenuGroup = {
    addItem: (key: string, item: SlashMenuItem) => unknown;
  };
  type SlashMenuBuilder = {
    addGroup: (key: string, label: string) => SlashMenuGroup;
    // 往已有的「进阶」组追加,不新起一组 —— 附件和图片/代码块/表格同属「插入内容」。
    getGroup: (key: string) => SlashMenuGroup;
  };

  // crepe buildToolbar 钩子的 builder 结构 (真实类型是 GroupBuilder<ToolbarItem>)
  type ToolbarBuilder = {
    addGroup: (key: string, label: string) => {
      addItem: (
        key: string,
        item: { icon: string; label: string; active: () => boolean; onRun: (ctx: Ctx) => void }
      ) => unknown;
    };
  };

  const zhCNConfigs: Record<string, unknown> = {
    // / 斜杠菜单:文本 / 列表 / 进阶 三个分组的全部 label
    [Crepe.Feature.BlockEdit]: {
      textGroup: {
        label: '文本',
        text: { label: '正文', icon: '' },
        h1: { label: '标题 1', icon: '' },
        h2: { label: '标题 2', icon: '' },
        h3: { label: '标题 3', icon: '' },
        h4: { label: '标题 4', icon: '' },
        h5: { label: '标题 5', icon: '' },
        h6: { label: '标题 6', icon: '' },
        quote: { label: '引用', icon: '' },
        divider: { label: '分隔线', icon: '' }
      },
      listGroup: {
        label: '列表',
        bulletList: { label: '无序列表', icon: '' },
        orderedList: { label: '有序列表', icon: '' },
        taskList: { label: '任务列表', icon: '' }
      },
      advancedGroup: {
        label: '进阶',
        image: { label: '图片', icon: '' },
        codeBlock: { label: '代码块', icon: '' },
        table: { label: '表格', icon: '' }
      },
      // 追加「图表」组 (buildMenu 在默认分组构建完之后调用, 只增不改):
      // 插入标准 ```mermaid 代码围栏, 预览由下方 CodeMirror.renderPreview 提供
      buildMenu: (builder: SlashMenuBuilder) => {
        // 「附件」并进已有的「进阶」组(图片/代码块/表格旁边),不另起一组。
        // ⚠️ 复用组件内的 insertFiles 与 slashFileInput:onRun 同步、选文件异步,
        //    这里只负责清掉 /附件 触发串 + 唤起文件选择器,插入交给 input 的 onchange。
        builder.getGroup('advanced').addItem('attachment', {
          // 与同组原生项一致：纯文字、短标签，不给这一项单独加图标。
          label: '附件',
          icon: '',
          onRun: (ctx) => {
            if (readonly) return;
            ctx.get(commandsCtx).call(clearTextInCurrentBlockCommand.key);
            slashFileInput?.click();
          }
        });
        builder.addGroup('diagram', '图表').addItem('mermaid', {
          label: 'Mermaid 图表',
          icon: mermaidSlashIcon,
          onRun: (ctx) => {
            const commands = ctx.get(commandsCtx);
            commands.call(clearTextInCurrentBlockCommand.key);
            commands.call(addBlockTypeCommand.key, {
              nodeType: codeBlockSchema.type(ctx),
              attrs: { language: 'mermaid' }
            });
          }
        });
      }
    },
    // 顶栏标题下拉 (段落、标题 1~6)
    [Crepe.Feature.TopBar]: {
      headingOptions: [
        { label: '正文', level: null },
        { label: '标题 1', level: 1 },
        { label: '标题 2', level: 2 },
        { label: '标题 3', level: 3 },
        { label: '标题 4', level: 4 },
        { label: '标题 5', level: 5 },
        { label: '标题 6', level: 6 }
      ]
    },
    // 选中文字浮起 toolbar:按钮 tooltip + 在默认按钮后追加「标注」
    // (选中文本时只出现这一个浮层,不再叠自己的标注按钮)
    [Crepe.Feature.Toolbar]: {
      boldLabel: '加粗',
      italicLabel: '斜体',
      strikethroughLabel: '删除线',
      codeLabel: '行内代码',
      linkLabel: '链接',
      buildToolbar: (builder: ToolbarBuilder) => {
        builder.addGroup('annotate', 'Annotation').addItem('annotate', {
          icon: ANNOT_ICON,
          label: '标注',
          active: () => false,
          onRun: openAnnotComposerFromToolbar
        });
      }
    },
    // 图片块:上传按钮 / 图片说明 placeholder — 和 onUpload 等合并到 ImageBlockFeatureConfig
    // (Key 'image-block' 由下方显式赋值,避免 spread 覆盖)
    // 链接 tooltip:编辑 / 移除 / 确定按钮 + placeholder
    [Crepe.Feature.LinkTooltip]: {
      editButton: '编辑',
      removeButton: '移除',
      confirmButton: '确定',
      inputPlaceholder: '粘贴或输入链接'
    },
    // 代码块:搜索语言 placeholder / 复制按钮 / 预览切换 + 深色语法高亮
    [Crepe.Feature.CodeMirror]: {
      searchPlaceholder: '搜索语言',
      copyText: '复制',
      copyIcon: CODE_COPY_ICON,
      previewToggleText: (previewOnly: boolean) => (previewOnly ? '编辑' : '隐藏'),
      theme: syntaxHighlighting(codeBlockHighlight),
      // Mermaid 图表内联实时预览 (标准 ```mermaid 围栏, 存储即 GitHub 兼容 markdown):
      //   - 返回 undefined = 异步渲染, 完成后回调 applyPreview; 旧预览保留到新图就绪, 不闪 loading
      //   - 返回 null = 无预览 (非 mermaid 语言 / 空内容) → 不显示预览与切换按钮, 行为同前
      //   - previewOnlyByDefault 刻意不设: 跟随 getReadOnly() —— 编辑态代码+预览并显 (即改即见),
      //     只读态只显图; 用户也可用块上的「编辑/隐藏」按钮手动切换
      //   - 预览面板自带 SVG 级 DOMPurify (foreignObject 仅允许 SVG 内), mermaid 侧 securityLevel:'strict'
      previewLabel: '图表预览',
      previewLoading: '渲染中…',
      renderPreview: (
        language: string,
        content: string,
        applyPreview: (value: string | HTMLElement | null) => void
      ) => {
        if (language.toLowerCase() !== 'mermaid') return null;
        if (!content.trim()) return null;
        renderMermaid(content)
          .then((result) => {
            if ('svg' in result) {
              applyPreview(`<div class="mermaid-diagram">${result.svg}</div>`);
            } else {
              // HTMLElement + textContent: 错误信息不经 HTML 解析, 杜绝注入也免转义
              const errEl = document.createElement('div');
              errEl.className = 'mermaid-render-error';
              errEl.textContent = result.error;
              applyPreview(errEl);
            }
          })
          .catch(() => {});
        return undefined;
      }
    }
  };

  // ---------- 在表格单元格里粘贴一块表格：并进当前表，别把原表劈开 ----------
  /**
   * 实测（2026-10-09）：光标落在单元格里时，默认路径 `replaceSelection(表格 slice)` 在单元格里
   * **放不下** ⇒ ProseMirror 退到「最近的能容纳它的祖先」插入 ⇒ **把原表劈成两半**，中间多插一张表。
   *
   * 这里挂**视图级** `handlePaste`：prosemirror-view 的 `someProp` 先看视图 props、再看插件 props
   * （`prosemirror-view/dist/index.js:5685`），而 Milkdown 的剪贴板插件是**插件级** props
   * ⇒ 我们一定先跑；且只在「该管」时 `return true`，其余一律交回默认路径。
   *
   * ⚠️ 判据全在 `$lib/features/wiki/table-paste.ts`（`planTablePaste`），这里只负责按方案改文档。
   */
  function readPastedTable(html: string, schema: Schema): string[][] | null {
    const template = document.createElement('template');
    template.innerHTML = html;
    const slice = ProseMirrorDOMParser.fromSchema(schema).parseSlice(
      template.content.cloneNode(true) as DocumentFragment
    );
    let out: string[][] | null = null;
    slice.content.descendants((node) => {
      if (out) return false;
      if (node.type.name !== 'table') return true;
      const rows: string[][] = [];
      node.forEach((row) => {
        const cells: string[] = [];
        row.forEach((cell) => cells.push(cell.textContent));
        rows.push(cells);
      });
      out = rows;
      return false;
    });
    return out;
  }

  function handleCellTablePaste(view: EditorView, event: ClipboardEvent): boolean {
    const html = event.clipboardData?.getData('text/html') ?? '';
    if (!html) return false; // 纯文本粘贴：单元格装得下，走默认路径

    const { state } = view;
    const cursor = state.selection.$from;

    // 光标必须在单元格里（= planTablePaste 的 inCell）
    let cellDepth = -1;
    for (let d = cursor.depth; d > 0; d--) {
      const name = cursor.node(d).type.name;
      if (name === 'table_cell' || name === 'table_header') { cellDepth = d; break; }
    }
    if (cellDepth < 0) return false;
    let tableDepth = -1;
    for (let d = cellDepth; d > 0; d--) {
      if (cursor.node(d).type.name === 'table') { tableDepth = d; break; }
    }
    if (tableDepth < 0) return false;

    const schema = state.schema;
    const tableNode = cursor.node(tableDepth);
    const plan = planTablePaste({
      inCell: true,
      currentRowIndex: cursor.index(tableDepth),
      currentCols: tableNode.child(0).childCount,
      pasted: readPastedTable(html, schema)
    });
    if (plan.mode === 'pass') return false;

    const tr = state.tr;

    // 单个单元格 ⇒ 当文本填进当前格
    if (plan.mode === 'inline') {
      tr.insertText(plan.text, cursor.pos, state.selection.to);
      view.dispatch(tr);
      return true;
    }

    const rowType = schema.nodes.table_row;
    const cellType = schema.nodes.table_cell;
    const headerCellType = schema.nodes.table_header;
    const paraType = schema.nodes.paragraph;
    if (!rowType || !cellType || !headerCellType || !paraType) return false;

    const buildCell = (type: ProseMirrorNode['type'], text: string) =>
      type.create(null, paraType.create(null, text ? schema.text(text) : null));

    // 已有行：列数不够就补空格撑宽（表头补的是 table_header）
    const rows: ProseMirrorNode[] = [];
    tableNode.forEach((row) => {
      if (row.childCount >= plan.cols) { rows.push(row); return; }
      const isHeaderRow = row.type.name === 'table_header_row';
      const cells: ProseMirrorNode[] = [];
      for (let c = 0; c < plan.cols; c++) {
        cells.push(c < row.childCount ? row.child(c) : buildCell(isHeaderRow ? headerCellType : cellType, ''));
      }
      rows.push(row.type.create(row.attrs, cells));
    });

    // ⚠️ 列数取 max(当前表, 粘进来的)：粘进来的更宽就把表撑宽，而不是把多出来的列悄悄丢掉
    const inserted = plan.rows.map((cells) =>
      rowType.create(null, cells.map((text) => buildCell(cellType, text)))
    );
    const at = plan.afterRowIndex + 1;
    const merged = [...rows.slice(0, at), ...inserted, ...rows.slice(at)];
    // 表的内容式是 `table_header_row table_row+`，插完仍要至少留一个数据行
    if (!merged.some((r) => r.type.name === 'table_row')) return false;

    // 整体替换这张表：一步完成 ⇒ 一次撤销就能回去
    const tablePos = cursor.before(tableDepth);
    tr.replaceWith(tablePos, tablePos + tableNode.nodeSize, tableNode.type.create(tableNode.attrs, merged));
    view.dispatch(tr);
    return true;
  }

  // 初次创建 Crepe 编辑器 (只跑一次,仅依赖 hostEl)
  $effect(() => {
    if (!hostEl) return;
    const host = hostEl;
    let destroyed = false;

    const editor = new Crepe({
      root: host,
      defaultValue: '',
      features: {
        [Crepe.Feature.Latex]: false
      },
      featureConfigs: {
        [Crepe.Feature.Placeholder]: { text: '在这里开始书写，输入 / 唤起更多功能…', mode: 'block' },
        [Crepe.Feature.ImageBlock]: {
          onUpload: uploadImage,
          inlineOnUpload: uploadImage,
          blockOnUpload: uploadImage,
          blockUploadButton: '上传图片',
          blockCaptionPlaceholderText: '添加图片说明…',
          blockUploadPlaceholderText: '或粘贴图片 URL',
          inlineUploadButton: '上传',
          inlineUploadPlaceholderText: '粘贴图片 URL',
          // 显示高度上限: Crepe 默认按「容器宽 × 宽高比」定高, 方形/竖长图一插进来就撑满整屏。
          // clamp 在 onImageLoad 与拖拽缩放两处都生效 (组件原生逻辑), 即图片永远不超高。
          // 下方 CSS 配合 object-fit:contain + width:auto, 限高后宽度按比例收缩, 不裁切不变形。
          maxHeight: 480
        },
        ...zhCNConfigs
      }
    });
    crepe = editor;
    editor.editor
      .use(collab)
      .use(imageBlockSchemaOverride)
      .use(attachmentDecoration)
      .use(chipDeleteGuard)
      .use(taskLinkDecoration)
      .use(mentionPopup)
      .use(mentionDecoration)
      .use(docLinkDecoration)
      .use(annotationDecoration)
      .use(agentFlash);

    // 视图级 handlePaste：只接管「在表格单元格里粘贴一块表格」这一种情况
    editor.editor.config((ctx) => {
      ctx.update(editorViewOptionsCtx, (prev) => ({ ...prev, handlePaste: handleCellTablePaste }));
    });

    // markdownUpdated 监听器只注册一次,通过 currentDoc ref 读当前 ydoc
    editor.on((listener) => {
      listener.markdownUpdated((_ctx, markdown) => {
        const doc = currentDoc.value;
        if (!doc) return;
        const mirror = doc.getText('content');
        const cur = mirror.toString();
        if (cur !== markdown) applyTextDiff(mirror, cur, markdown);
        currentOnChange.value(markdown);
      });
    });

    (async () => {
      try {
        await editor.create();
        if (destroyed) return;
        // collab 服务此时已 bindCtx,后续 ydoc 变化通过单独的 effect 重新 bind
        const svc = editor.editor.ctx.get(collabServiceCtx);
        collabService = svc;
        editor.setReadonly(readonly);
        ready = true;
        // collabService 就绪后绑定一次。★ 这里**不是**唯一入口 —— 下面的 $effect 也会绑，
        // 两者靠 boundDoc/boundAw 去重。
        // 2026-10-02 前这里是唯一入口，而树内切换时编辑器比新文档的 ydoc 先挂载完，
        // 条件 `ydoc && awareness` 为假 → 协同从未绑上 → 正文空 + 敲字静默丢失。
        bindCurrent();
        // onReady 会同步触发父组件 syncAndSeed → applyTemplate,要求已完成 bindDoc
        onReady();
      } catch (e) {
        if (!destroyed) toast.error('编辑器初始化失败: ' + (e instanceof Error ? e.message : String(e)));
      }
    })();

    // 非图片文件粘贴/拖拽拦截 (只在创建 effect 里绑一次,组件卸载时解绑)
    const onPaste = (e: ClipboardEvent) => {
      if (readonly) return;
      const files = Array.from(e.clipboardData?.items ?? [])
        .filter((i) => i.kind === 'file')
        .map((i) => i.getAsFile())
        .filter((f): f is File => !!f && !f.type.startsWith('image/'));
      if (files.length) {
        e.preventDefault();
        e.stopPropagation();
        void insertFiles(files);
      }
    };
    const onDrop = (e: DragEvent) => {
      if (readonly) return;
      const files = Array.from(e.dataTransfer?.files ?? []).filter((f) => !f.type.startsWith('image/'));
      if (files.length) {
        e.preventDefault();
        e.stopPropagation();
        void insertFiles(files);
      }
    };
    host.addEventListener('paste', onPaste, true);
    host.addEventListener('drop', onDrop, true);

    // 站内文档链接（`/wiki/<uuid>`）的点击策略 —— 用户 2026-10-08：
    // 「点错了呢，或者仅仅是想落个光标，你就跳转到另外的文档了，有点怪」。
    // ⇒ 单击**不导航**，只落光标 + 把链接浮层叫回来（浮层上是编辑 / 移除 / 复制链接）；
    //    想打开就**再点一次**同一个链接（1.5s 内），或 Ctrl/Cmd + 点击（交给浏览器新开）。
    //
    // ⚠️ 「再点一次」用**时间窗**判断，不能看 selection —— 我这个 handler 挂的是 `click`，
    //    而 PM 在更早的 `mousedown` 就已经把光标落到点击位置了 ⇒ 第一次点击时
    //    「光标是否已在这个链接上」就已经是 true，判断会直接放行、等于没拦。
    let lastDocLinkClick: { href: string; at: number } | null = null;
    // 外链 / 其它站内链接（/p/、/manual/、/projects/…）的「再点一次才跳」时间窗 ——
    // 与文档链接同一套（见 isDocLinkHref 分支），让所有链接的点击行为一致。
    let lastOtherLinkClick: { href: string; at: number } | null = null;
    // 附件链接：点击弹预览，不走浏览器导航 —— 后端对 wiki 文件发 attachment，导航过去只会触发下载。
    // 判据直接用 href + 文字（不依赖 Decoration 生成的 DOM）：装饰层怎么嵌套都不影响点击。
    const onClick = (e: MouseEvent) => {
      const el = e.target as Element | null;
      if (!el) return;
      // Decoration 的 span 可能套在 <a> 里面、也可能包在 <a> 外面，两种都覆盖：
      // 先看是否落在装饰层里，再去找它的 <a>；否则退回最近的 <a>。
      const att = el.closest?.('.wiki-att') ?? null;
      const a = (att?.querySelector('a[href]') ?? el.closest?.('a[href]')) as HTMLAnchorElement | null;
      if (!a) return;
      const href = a.getAttribute('href') ?? '';
      // 站内文档链接：单击只落光标、不导航（策略见上面 isDocLinkHref 处的注释）。
      if (isDocLinkHref(href)) {
        if (e.ctrlKey || e.metaKey) return;
        const now = Date.now();
        if (lastDocLinkClick && lastDocLinkClick.href === href && now - lastDocLinkClick.at < 1500) {
          lastDocLinkClick = null;
          return;
        }
        e.preventDefault();
        e.stopPropagation();
        lastDocLinkClick = { href, at: now };
        // 浮层被插件在 `pointerdown`（捕获阶段）里 hide 掉了（`_onOutsidePointerDown`），
        // 这里补一次 `mousemove` 把它叫回来 —— 插件本来就是 `mousemove` + 50ms debounce 才显示。
        // 冒泡到 PM 的 `view.dom` 即可，不必自己去拿 EditorView。
        a.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, clientX: e.clientX, clientY: e.clientY }));
        return;
      }
      // @人 chip：它**没有可去的页面**（`/users/<id>` 只是存 id 的载体），所以一律不导航 ——
      // 和文档链接同一套：落光标 + 把浮层叫回来（浮层上是编辑 / 移除 / 复制链接）。
      if (isMentionHref(href)) {
        e.preventDefault();
        e.stopPropagation();
        a.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, clientX: e.clientX, clientY: e.clientY }));
        return;
      }
      // 文档内引用任务（`/tasks/<key>` 链接）：单击跳任务详情（走 SPA，不做整页导航）。
      // 它是任务引用的**唯一**形态（裸文本 key 已不再点亮）；找不到 onTaskRef 回调时退回默认导航。
      if (isTaskLinkHref(href)) {
        if (!onTaskRef) return;
        e.preventDefault();
        e.stopPropagation();
        onTaskRef(isTaskLinkHref(href)!.key);
        return;
      }
      const info = attachmentLinkOf(href, a.textContent ?? '');
      // 非附件链接（外链 / 其它站内链接）：与文档链接 chip 同一套「安全点击」——
      // 单击只落光标、把链接浮层叫回来，**不导航**；1.5s 内再点一次才跳（同 isDocLinkHref 分支）。
      // （此前这类链接会直接浏览器跳转，写文档时一不小心中途点走很恼火 —— 用户 2026-10-13。）
      if (!info) {
        if (e.ctrlKey || e.metaKey) return;
        const now = Date.now();
        if (lastOtherLinkClick && lastOtherLinkClick.href === href && now - lastOtherLinkClick.at < 1500) {
          lastOtherLinkClick = null;
          return;
        }
        e.preventDefault();
        e.stopPropagation();
        lastOtherLinkClick = { href, at: now };
        // 浮层被插件在 `pointerdown`（捕获阶段）里 hide 掉了，补一次 `mousemove` 把它叫回来。
        a.dispatchEvent(new MouseEvent('mousemove', { bubbles: true, clientX: e.clientX, clientY: e.clientY }));
        return;
      }
      // 音/视频已在文档里**就地播放**（见 mediaParagraphs / mediaPlayerDom）⇒ 不弹预览窗。
      // 但也不能放行浏览器导航：后端对 wiki 文件发 attachment，导航过去会直接触发下载。
      if (info.kind === 'audio' || info.kind === 'video') {
        e.preventDefault();
        e.stopPropagation();
        return;
      }
      if (!onPreviewLink) return;
      e.preventDefault();
      e.stopPropagation();
      onPreviewLink({ url: info.url, name: info.name });
    };
    host.addEventListener('click', onClick, true);

    // 代码块「复制」按钮反馈: crepe 的 CopyButton 复制后只调 onCopy (默认 no-op), 零视觉反馈。
    // 按钮文字由 CSS 藏掉; 这里点中后把整个按钮内容换成对勾 svg + data-copied 染色, 1.5s 还原。
    // (真正的复制由 crepe 自己的 handler 完成, 含 textarea 兜底。)
    const onCopyClick = (e: MouseEvent) => {
      const btn = (e.target as Element | null)?.closest?.('.milkdown-code-block .copy-button');
      if (!(btn instanceof HTMLElement) || btn.dataset.copied) return;
      btn.dataset.copied = '1';
      const original = btn.innerHTML;
      btn.innerHTML = CODE_CHECK_ICON;
      btn.title = '已复制';
      setTimeout(() => {
        delete btn.dataset.copied;
        btn.innerHTML = original;
        btn.title = '复制代码';
      }, 1500);
    };
    host.addEventListener('click', onCopyClick);

    // 链接浮层是插件在 `mousemove` 之后**异步** append 到 `.milkdown` 的，没有可挂钩的回调 ⇒ 观察 DOM。
    // attributeFilter 只认 data-show / href：① 覆盖「浮层显形」与「换成了另一条链接」两个时刻；
    // ② 我们自己写的 data-wiki-media-link 不在过滤列表里 ⇒ 不会自己触发自己（无循环）。
    tipMarkObserver = new MutationObserver(() => markMediaLinkPopups());
    tipMarkObserver.observe(host, {
      subtree: true,
      childList: true,
      attributes: true,
      attributeFilter: ['data-show', 'href']
    });
    markMediaLinkPopups();

    return () => {
      destroyed = true;
      ready = false;
      host.removeEventListener('paste', onPaste, true);
      host.removeEventListener('drop', onDrop, true);
      host.removeEventListener('click', onClick, true);
      host.removeEventListener('click', onCopyClick);
      tipMarkObserver?.disconnect();
      tipMarkObserver = null;
      collabService?.disconnect();
      collabService = null;
      boundDoc = null;
      boundAw = null;
      detachMediaWidths();
      void editor.destroy();
      if (crepe === editor) crepe = null;
    };
  });

  // ydoc/awareness 变化 → 重新绑定 collab (不销毁 Crepe DOM)
  // ★ 必须先把四个依赖**全部读出来**再判空。写成 `if (!a || !b || …) return` 时，
  //   一旦前一个为 null 就短路，后面的值**不会被追踪** → effect 变成零依赖、只跑一次。
  //   2026-10-02 之前的写法正是如此：首跑时 collabService 还是 null，`||` 在那里就短路，
  //   ydoc/awareness 从没被读到 → 树内切换时永远绑不上 → 正文空 + 静默丢字。
  $effect(() => {
    const ed = crepe, svc = collabService, doc = ydoc, aw = awareness;
    if (!ed || !svc || !doc || !aw) return;
    if (boundDoc === doc && boundAw === aw) return;
    bindCollab(doc, aw);
    boundDoc = doc;
    boundAw = aw;
    onReady();
  });

  // 权限热变更 → 只读态切换 (就绪前由创建流程负责初始值)
  $effect(() => {
    if (ready) crepe?.setReadonly(readonly);
  });

  /**
   * WS 同步完成(或降级模式拿到种子)后调用:
   *  - fragment 为空(旧 Y.Text 文档/全新文档): 用镜像旧内容或种子灌入
   *  - fragment 非空(新格式文档): 以 fragment 为准, 对齐镜像并返回当前 markdown
   */
  export function syncAndSeed(seedMarkdown: string): string {
    if (!ydoc || !collabService || !crepe) return seedMarkdown;
    const frag = ydoc.getXmlFragment('prosemirror');
    const mirror = ydoc.getText('content');
    if (frag.length === 0) {
      const source = mirror.toString() || seedMarkdown;
      collabService.applyTemplate(source, () => true);
    }
    const md = crepe.getMarkdown();
    const cur = mirror.toString();
    if (cur !== md) applyTextDiff(mirror, cur, md);
    return md;
  }

  /** 版本回滚: 强制整段替换编辑真源 (经 ySync 广播到所有端) */
  export function replaceContent(markdown: string) {
    if (!collabService || readonly) return;
    collabService.applyTemplate(markdown, () => true);
  }

  /** 当前序列化 markdown (REST 降级保存用) */
  export function getMarkdown(): string {
    return crepe?.getMarkdown() ?? '';
  }

  type TextRange = { from: number; to: number };

  /** 在单个文本节点内找一段文字（跨 mark 的文本会被拆成多个节点，靠调用方的降级前缀兜）。 */
  function scanTextNode(doc: EditorState['doc'], needle: string): TextRange | null {
    let hit: TextRange | null = null;
    doc.descendants((node, pos) => {
      if (hit) return false;
      if (!node.isText || !node.text) return true;
      const i = node.text.indexOf(needle);
      if (i >= 0) hit = { from: pos + i, to: pos + i + needle.length };
      return true;
    });
    return hit;
  }

  /** 定位串可能带 markdown 标记（`##` / `**`）：先整段找，再剥掉标记、逐步缩短前缀重试。 */
  function findTextRange(doc: EditorState['doc'], raw: string): TextRange | null {
    const plain = raw.replace(/[*_`#>~[\]()!]/g, '').trim();
    const candidates = [raw.trim(), plain, plain.slice(0, 24), plain.slice(0, 12)]
      .filter((s, i, all) => s.length >= 4 && all.indexOf(s) === i);
    for (const cand of candidates) {
      const hit = scanTextNode(doc, cand);
      if (hit) return hit;
    }
    return null;
  }

  /**
   * 滚到并短暂高亮「agent 刚改的那段」—— 由文档页在 `?agentFocus=` 自动打开时调用。
   *
   * 只做视图层的事：选中该段 + Decoration 高亮，2.6 秒后清掉，不改文档模型、不发协同 update。
   * 返回 `false` 表示还没找到（协作内容可能仍在同步），调用方负责短轮询重试。
   */
  export function revealText(raw: string): boolean {
    const view = crepe?.editor.ctx.get(editorViewCtx);
    if (!view || !raw.trim()) return false;
    const hit = findTextRange(view.state.doc, raw);
    if (!hit) return false;
    view.dispatch(view.state.tr.setSelection(TextSelection.create(view.state.doc, hit.from, hit.to)).scrollIntoView());
    view.dispatch(view.state.tr.setMeta(agentFlashKey, hit));
    if (flashTimer) clearTimeout(flashTimer);
    flashTimer = setTimeout(() => {
      flashTimer = null;
      const v = crepe?.editor.ctx.get(editorViewCtx);
      v?.dispatch(v.state.tr.setMeta(agentFlashKey, null));
    }, 2600);
    return true;
  }

  /** 供父组件工具栏按钮调用: 图片插 image 节点, 其他文件插链接节点 */
  export async function insertFiles(files: Iterable<File>) {
    if (readonly || !crepe) return;
    for (const file of files) {
      uploading++;
      try {
        const isImage = file.type.startsWith('image/');
        const uploader = isImage ? onImageUpload : onFileUpload;
        if (!uploader) continue;
        const res = await uploader(file);
        if (!res) continue;
        const label = escapeLabel(isImage ? file.name.replace(/\.[^.]+$/, '') : file.name);
        crepe.editor.action(insert(`${isImage ? '!' : ''}[${label}](${res.url})`));
      } catch (e) {
        toastErr(e, `「${file.name}」上传失败`);
      } finally {
        uploading--;
      }
    }
  }

  /**
   * 供父组件工具栏按钮调用：在光标处**行内**插入一条指向另一篇文档的链接。
   *
   * ⚠️ 用 `/wiki/<id>` 而**不是** `/p/<id>`：后者是**公开分享**地址，站内互链会绕开登录与权限。
   * 形状与 `insertMention` **完全同一套路**：造一个带 link mark 的 text 节点、就地 `replaceWith`。
   * 后端保存时会把这类链接解析进 `wiki_references`，反链面板才有数据来源。
   */
  export function insertDocLink(target: { id: string; title: string }, range: { from: number; to: number } | null = null) {
    if (readonly || !crepe) return;
    const view = crepe.editor.ctx.get(editorViewCtx);
    const linkMark = view?.state.schema.marks.link;
    if (!view || !linkMark) {
      // 兜底：拿不到 schema 时退回插 markdown 文本（难看，但至少不丢用户选的文档）
      crepe.editor.action(insert(`[${escapeLabel(target.title)}](/wiki/${target.id})`));
      return;
    }
    const { state } = view;
    const size = state.doc.content.size;
    const clamp = (n: number) => Math.max(0, Math.min(n, size));
    let from = range ? clamp(range.from) : state.selection.from;
    let to = range ? clamp(range.to) : state.selection.to;
    if (to < from) [from, to] = [to, from];
    // ⚠️ 只有由 @ 引用浮层触发（有 range）才校验那段以 `@` 开头 —— 校验失败退回光标处插入
    //   （见 `insertMention` 同样注释：宿主报上来的区间可能已过期）。
    if (range && state.doc.textBetween(from, Math.min(from + 1, size)) !== '@') {
      from = state.selection.from;
      to = state.selection.to;
    }
    // 代码块之类**不允许 link mark** 的位置：退化成纯文本，别让事务变成非法内容
    // （`replaceWith` 撞上非法内容会直接抛 `Invalid content for node type`）。
    if (!state.selection.$from.parent.type.allowsMarkType(linkMark)) {
      view.dispatch(state.tr.insertText(target.title, from, to).scrollIntoView());
      view.focus();
      return;
    }
    // ⚠️⚠️ **行内插入**：就地 `replaceWith` 一个带 link mark 的 text 节点。
    //    **不要用 `insert(markdown)`** —— 那条路是**块级**插入（`replaceSelection` +
    //    `openStart/openEnd = 1`），会把光标所在段落**切成两段**、卡片独占一行，
    //    插完光标还落在新段开头（2026-10-08 用户报「不要把文档切成两段」）。
    const node = state.schema.text(target.title, [linkMark.create({ href: `/wiki/${target.id}` })]);
    // ⚠️⚠️ 必须显式 `setStoredMarks`：插完光标落在新节点**后面**，而那里的 `marks()` 含 `link`
    //   （就是刚插进去这个节点带的）⇒ 接着打的字会**继承 link、被并进链接文字里**
    //   （2026-10-08 实测：链接变成「未命名文档QQQ」，用户明确要求「插入完成之后可以继续输入文本」）。
    //   清掉 `link`、保留其余 mark —— 在加粗文字里插链接，后面接着打仍然加粗。
    const keep = state.doc.resolve(Math.min(from, to)).marks().filter((m) => m.type.name !== 'link');
    view.dispatch(state.tr.replaceWith(from, to, node).setStoredMarks(keep).scrollIntoView());
    // 插完把焦点交回编辑器，用户可以接着打字。
    view.focus();
  }

  /**
   * 把光标处那段 `@查询词` 整段替换成 @人 链接（内联补全浮层里选中某人后调用）。
   *
   * @param user  选中的人
   * @param range 那段 `@查询词` 的区间（编辑器 `mentionQueryAt` 算出来、经宿主传回来）；
   *              传 null 时退回「在光标处插入」。
   */
  export function insertMention(user: { id: string; name: string }, range: { from: number; to: number } | null) {
    if (readonly || !crepe) return;
    const view = crepe.editor.ctx.get(editorViewCtx);
    const linkMark = view?.state.schema.marks.link;
    if (!view || !linkMark) {
      // 兜底：拿不到 schema 时退回插 markdown 文本（难看，但至少不丢用户选的人）
      crepe.editor.action(insert(`[@${escapeLabel(user.name)}](/users/${user.id})`));
      return;
    }
    const { state } = view;
    const size = state.doc.content.size;
    const clamp = (n: number) => Math.max(0, Math.min(n, size));
    let from = range ? clamp(range.from) : state.selection.from;
    let to = range ? clamp(range.to) : state.selection.to;
    if (to < from) [from, to] = [to, from];
    // ⚠️ 再确认一次「`from` 那一格真的是 `@`」：宿主报上来的区间可能已经过期
    //    （用户又敲了字 / 删了字），宁可多留一个 `@`，也不要吃掉用户别的字。
    if (state.doc.textBetween(from, Math.min(from + 1, size)) !== '@') {
      from = state.selection.from;
      to = state.selection.to;
    }
    // 代码块之类不允许 link mark 的位置：退化成纯文本（同 `insertDocLink`）。
    if (!state.selection.$from.parent.type.allowsMarkType(linkMark)) {
      view.dispatch(state.tr.insertText(`@${user.name}`, from, to).scrollIntoView());
      view.focus();
      return;
    }
    // ⚠️⚠️ 必须**直接造一个带 link mark 的 text 节点**，不能插纯文本。
    //   2026-10-08 实测踩到：早先这里是 `state.schema.text(link)`（纯文本）⇒ 插进去的是**字面量**
    //   `[@张三](/users/<uuid>)`，既没有 chip 样式（`mentionDecoration` 只认 link mark），
    //   用户还得在正文里看这一串原始 markdown 语法。走 `insert(markdown)` 也不行 ——
    //   那条路是块级插入，会切开段落、而且依赖「当前选区」与 `range` 错位。
    // ⚠️ 也**不用 `insertText`** —— 它会继承插入点的 marks，用户在一个链接里打 `@` 时
    //   插进去的就成了**嵌套链接**。显式只挂 link mark 才是干净的形状。
    const node = state.schema.text(`@${user.name}`, [linkMark.create({ href: `/users/${user.id}` })]);
    // ⚠️⚠️ 同 `insertDocLink`：不清 storedMarks 的话，紧接着打的字会继承 `link`
    //   被并进 chip（实测 `@鲍磊` 变成 `@鲍磊XYZ`）。
    const keep = state.doc.resolve(from).marks().filter((m) => m.type.name !== 'link');
    view.dispatch(state.tr.replaceWith(from, to, node).setStoredMarks(keep).scrollIntoView());
    // 插完把焦点交回编辑器，用户可以接着打字。
    view.focus();
  }

  /**
   * 文档内**引用任务**（docs/20 P0）：把光标处那段 `@查询词` 整段替换成**行内**任务 chip。
   *
   * 存储形态：标准 markdown 链接 `[任务Key 标题](/tasks/<key>)` —— 与 `@人`（`/users/<id>`）、
   * 文档链接（`/wiki/<id>`）同一哲学（真实路径，渲染出问题也只是 404），不新增自定义节点，
   * 天然过 markdown 序列化 / Yjs 协同 / 导出 .md / 搜索。
   *
   * ⚠️⚠️ 2026-10-09 改口径：**行内 chip，不是块级卡片**。早先这里自己造 `Slice(...,0,0)` 做块级
   *   插入（任务卡独占一行、后面再跟一个空段），用户明确否掉 ——「引用任务之后就换行了」，
   *   任务 chip 应该和文档链接 chip 一样**行内**、接着正文写。所以现在直接 `replaceWith` 一个
   *   带 link mark 的 text 节点，与 `insertMention` 完全同款。
   *
   * @param range 来自 @ 引用浮层选中的那些 `@查询词` 区间；给定时把这段整体换成 chip
   *              （否则 `@` 残留成多余文本）。
   *
   * ⚠️ 宿主**只做引用、不建关联**（2026-10-09 改口径，docs/20 §3.3b）：正文里插这一行即止，
   *    不调 `addTaskWikiLink`。「关联」走另一条路 —— 文档底部「关联任务」区块里新建任务。
   */
  export function insertTaskLink(task: { key: string; title: string }, range: { from: number; to: number } | null = null) {
    if (readonly || !crepe) return;
    const label = escapeLabel(`${task.key} ${task.title}`);
    const href = `/tasks/${task.key}`;
    const view = crepe.editor.ctx.get(editorViewCtx);
    const linkMark = view?.state.schema.marks.link;
    if (!view || !linkMark) {
      // 兜底：拿不到 schema 时退回插 markdown 文本（难看，但至少不丢用户选的任务）
      crepe.editor.action(insert(`[${label}](${href})`));
      return;
    }
    const { state } = view;
    const size = state.doc.content.size;
    const clamp = (n: number) => Math.max(0, Math.min(n, size));
    let from = range ? clamp(range.from) : state.selection.from;
    let to = range ? clamp(range.to) : state.selection.to;
    if (to < from) [from, to] = [to, from];
    // ⚠️ 再确认一次「`from` 那一格真的是 `@`」：宿主报上来的区间可能已经过期（用户又敲了字），
    //    宁可多留一个 `@`，也不要吃掉用户别的字。
    if (range && state.doc.textBetween(from, Math.min(from + 1, size)) !== '@') {
      from = state.selection.from;
      to = state.selection.to;
    }
    // 代码块之类不允许 link mark 的位置：退化成纯文本（同 `insertMention`）。
    if (!state.selection.$from.parent.type.allowsMarkType(linkMark)) {
      view.dispatch(state.tr.insertText(label, from, to).scrollIntoView());
      view.focus();
      return;
    }
    // ⚠️⚠️ 必须**直接造一个带 link mark 的 text 节点**（同 `insertMention`），不能插纯文本、
    //    也不能走 `insert(markdown)`：前者会插进字面量 `[KEY 标题](/tasks/KEY)`（用户看到一串
    //    markdown 语法），后者是**块级**插入、会切开段落且依赖「当前选区」与 `range` 错位。
    const node = state.schema.text(label, [linkMark.create({ href })]);
    // ⚠️⚠️ 必须清掉 stored mark 里的 `link`：不然紧接着打的字会继承 link、被并进 chip
    //    （= 在改任务名）。更坑的是光标此后一直带 link mark，`mentionQueryAt` 见 link 直接
    //    return null ⇒ **在同一位置再也 @ 不出浮层**，只能刷新（用户 2026-10-09 报的
    //    「删掉引用后再 @ 唤不起浮层」就是这个）。同 `insertDocLink` / `insertMention`。
    const keep = state.doc.resolve(from).marks().filter((m) => m.type.name !== 'link');
    view.dispatch(state.tr.replaceWith(from, to, node).setStoredMarks(keep).scrollIntoView());
    // 插完把焦点交回编辑器，用户可以接着打字。
    view.focus();
  }

  /**
   * 取当前光标（selection head）的**视口坐标**，供宿主把浮层定位在光标旁。
   * 无选区/编辑器不可用时返回 null。与 `mentionPopup` 的 `coordsAtPos` 同一套。
   */
  export function getCaretPos(): { left: number; top: number; bottom: number } | null {
    if (!crepe) return null;
    const view = crepe.editor.ctx.get(editorViewCtx);
    if (!view) return null;
    const { selection } = view.state;
    const coords = view.coordsAtPos(selection.head);
    if (!coords) return null;
    return { left: coords.left, top: coords.top, bottom: coords.bottom };
  }
</script>

<div class="editor-wrap">
  <div class="crepe-host" class:readonly bind:this={hostEl}></div>
  <!-- / 菜单「附件」项唤起:Crepe onRun 同步,选文件异步,插入统一走 insertFiles。 -->
  <input
    bind:this={slashFileInput}
    type="file"
    multiple
    hidden
    onchange={(e) => {
      const input = e.currentTarget;
      const files = Array.from(input.files ?? []);
      if (files.length) void insertFiles(files);
      input.value = '';
    }}
  />
  {#if uploading > 0}
    <div class="upload-hint">附件上传中（{uploading}）…</div>
  {/if}

  {#if annotComposer}
    <div class="annot-composer" style="left:{annotComposer.x}px;top:{annotComposer.y}px">
      <textarea
        class="annot-input"
        bind:value={annotDraft}
        placeholder="写下批注…"
        rows={2}
        onkeydown={annotComposerKeydown}
        use:focusOnMount
      ></textarea>
      <div class="annot-actions">
        <button class="btn btn-secondary btn-sm" type="button" onclick={() => (annotComposer = null)}>取消</button>
        <button class="btn btn-primary btn-sm" type="button" disabled={annotSubmitting || !annotDraft.trim()} onclick={() => void submitAnnotation()}>
          {annotSubmitting ? '保存中…' : '保存'}
        </button>
      </div>
    </div>
  {/if}

  {#if annotViewObj}
    {@const a = annotViewObj}
    <div class="annot-view" style="left:{annotView!.x}px;top:{annotView!.y}px">
      <div class="annot-view-head">
        <strong>{a.author_name ?? '未知用户'}</strong>
        <span class="annot-time">{new Date(a.created_at).toLocaleString('zh-CN', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit' })}</span>
        <button type="button" class="annot-close" onclick={() => (annotView = null)} aria-label="关闭">×</button>
      </div>
      <!-- 不显示引用原文(2026-10-18 用户要求):浮层打开时正文对应区间已高亮,引用是重复信息 -->
      <p class="annot-body">{a.body}</p>
      {#if canOperateAnnotation(a)}
        <div class="annot-ops">
          <button
            type="button"
            class="annot-op"
            class:done={!!a.resolved_at}
            onclick={() => void onResolveAnnotation(a)}
          >
            {#if a.resolved_at}
              <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M6.5 3.5H11a3.5 3.5 0 1 1 0 7H4.5"/><path d="M7.5 7 4 10.5 7.5 14"/></svg>
              <span>恢复</span>
            {:else}
              <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 8.5 6 12l7.5-8"/></svg>
              <span>解决</span>
            {/if}
          </button>
          <button type="button" class="annot-op danger" onclick={() => void onDeleteAnnotation(a)}>
            <svg width="12" height="12" viewBox="0 0 16 16" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round"><path d="M2.5 4h11"/><path d="M6 4V2.5a.5.5 0 0 1 .5-.5h3a.5.5 0 0 1 .5.5V4"/><path d="M4 4l.6 9.4a1 1 0 0 0 1 .6h4.8a1 1 0 0 0 1-.6L12 4"/></svg>
            <span>删除</span>
          </button>
        </div>
      {/if}
    </div>
  {/if}
</div>

<style>
  .editor-wrap { position: relative; }

  /* Crepe 主题适配: 基座 frame-dark (应用默认暗色), light 时覆盖为 frame 浅色值 */
  .crepe-host :global(.milkdown) {
    --crepe-color-background: transparent;
    min-height: 58vh;
  }
  :global(:root[data-theme='light']) .crepe-host :global(.milkdown) {
    --crepe-color-background: transparent;
    --crepe-color-on-background: #1a1a1a;
    --crepe-color-surface: #f7f7f7;
    --crepe-color-surface-low: #ededed;
    --crepe-color-on-surface: #1c1c1c;
    --crepe-color-on-surface-variant: #4d4d4d;
    --crepe-color-outline: #a8a8a8;
    --crepe-color-primary: #333333;
    --crepe-color-secondary: #cfcfcf;
    --crepe-color-on-secondary: #000000;
    --crepe-color-inverse: #f0f0f0;
    --crepe-color-on-inverse: #1a1a1a;
    --crepe-color-inline-code: #ba1a1a;
    --crepe-color-error: #ba1a1a;
    --crepe-color-hover: #e0e0e0;
    --crepe-color-selected: #d5d5d5;
    --crepe-color-inline-area: #cacaca;
  }

  /* 代码块: 跟随站点主题 (深=GitHub-dark 面板, 浅=GitHub-light 面板), 与公开阅读页同一视觉。
     crepe code-mirror.css 的整套 chrome (底/工具行/gutter/搜索面板/语言下拉) 都走
     --crepe-color-* 变量, 在代码块作用域覆盖即换肤; 语法色由上方 HighlightStyle 注入 (--code-hl-*)。
     ⚠️ crepe 不给代码块/语言下拉设 color (文本继承 body 色, 浅主题下是深字压深底 = 看不清)
        ⇒ 必须在这里显式 color —— 用户 2026-10-14 截图实证。 */
  .crepe-host :global(.milkdown .milkdown-code-block) {
    --crepe-color-surface: #0f172a;
    --crepe-color-surface-low: #1e293b;
    --crepe-color-on-surface: #e2e8f0;
    --crepe-color-on-surface-variant: #94a3b8;
    --crepe-color-outline: #475569;
    --crepe-color-hover: #263449;
    --crepe-color-secondary: #263449;
    --crepe-color-on-secondary: #e2e8f0;
    --code-hl-comment: #8b98ab;
    --code-hl-keyword: #ff7b72;
    --code-hl-string: #a5d6ff;
    --code-hl-number: #79c0ff;
    --code-hl-fn: #d2a8ff;
    --code-hl-type: #ffa657;
    --code-hl-prop: #79c0ff;
    --code-hl-tag: #7ee787;
    --code-hl-text: #e2e8f0;
    --code-hl-def: #ffa657;
    --code-hl-op: #c9d1d9;
    --code-hl-link: #a5d6ff;
    --code-hl-meta: #8b98ab;
    --code-hl-deleted: #ffa198;
    --code-hl-inserted: #7ee787;
    color: var(--crepe-color-on-surface);
    border: 1px solid rgba(148, 163, 184, 0.22);
    border-radius: 8px;
  }
  :global(:root[data-theme='light']) .crepe-host :global(.milkdown .milkdown-code-block) {
    --crepe-color-surface: #f6f8fa;
    --crepe-color-surface-low: #eaeef2;
    --crepe-color-on-surface: #1f2328;
    --crepe-color-on-surface-variant: #57606a;
    --crepe-color-outline: #8c959f;
    --crepe-color-hover: #dfe4ea;
    --crepe-color-secondary: #e2e8f0;
    --crepe-color-on-secondary: #1f2328;
    --code-hl-comment: #6e7781;
    --code-hl-keyword: #cf222e;
    --code-hl-string: #0a3069;
    --code-hl-number: #0550ae;
    --code-hl-fn: #8250df;
    --code-hl-type: #953800;
    --code-hl-prop: #0550ae;
    --code-hl-tag: #116329;
    --code-hl-text: #1f2328;
    --code-hl-def: #953800;
    --code-hl-op: #57606a;
    --code-hl-link: #0a3069;
    --code-hl-meta: #6e7781;
    --code-hl-deleted: #82071e;
    --code-hl-inserted: #116329;
    border-color: rgba(31, 35, 40, 0.15);
  }
  .crepe-host :global(.milkdown .milkdown-code-block .cm-content) {
    font-family: var(--font-mono);
    font-size: 12.5px;
    line-height: 1.65;
  }
  .crepe-host :global(.milkdown .milkdown-code-block .cm-gutters) {
    background: transparent;
    border-right: 1px solid color-mix(in srgb, var(--crepe-color-on-surface) 10%, transparent);
    color: color-mix(in srgb, var(--crepe-color-on-surface) 45%, transparent);
  }
  .crepe-host :global(.milkdown .milkdown-code-block .cm-activeLine) {
    background: color-mix(in srgb, var(--crepe-color-on-surface) 6%, transparent);
  }
  .crepe-host :global(.milkdown .milkdown-code-block .cm-activeLineGutter) {
    background: transparent;
    color: var(--crepe-color-on-surface-variant);
  }
  .crepe-host :global(.milkdown .milkdown-code-block .cm-cursor) {
    border-left-color: var(--crepe-color-on-surface);
  }
  .crepe-host :global(.milkdown .milkdown-code-block .cm-selectionBackground),
  .crepe-host :global(.milkdown .milkdown-code-block .cm-editor.cm-focused .cm-selectionBackground) {
    background: rgba(56, 139, 253, 0.32);
  }
  /* 复制按钮只留图标：crepe 的 `copyText: ''` 会 fallback 成 "Copy"，用 CSS 把文字藏掉。
     特异性要压住 crepe 的 .milkdown .milkdown-code-block .tools .tools-button-group button 那条。 */
  .crepe-host :global(.milkdown .milkdown-code-block .tools .tools-button-group button.copy-button) {
    font-size: 0;
    gap: 0;
  }
  /* 复制按钮「已复制」反馈 (配合上方 onCopyClick 委托; 特异性要压住 crepe 的
     .milkdown .milkdown-code-block .tools .tools-button-group button{, svg} 两条) */
  .crepe-host :global(.milkdown .milkdown-code-block .tools .tools-button-group button.copy-button[data-copied]) {
    color: var(--code-hl-inserted);
  }
  .crepe-host :global(.milkdown .milkdown-code-block .tools .tools-button-group button.copy-button[data-copied] svg) {
    fill: var(--code-hl-inserted);
  }
  /* Mermaid 预览: 图居中 + 上限高; 语法错误显红条 (配色沿用代码块深浅主题变量) */
  .crepe-host :global(.milkdown .milkdown-code-block .preview-panel .preview .mermaid-diagram) {
    display: flex;
    justify-content: center;
    padding: 12px 8px;
    overflow: auto;
    max-height: 480px;
  }
  .crepe-host :global(.milkdown .milkdown-code-block .preview-panel .preview .mermaid-render-error) {
    margin: 8px 12px 12px;
    padding: 8px 12px;
    border-left: 3px solid var(--code-hl-deleted);
    border-radius: 4px;
    background: color-mix(in srgb, var(--code-hl-deleted) 10%, transparent);
    color: var(--code-hl-deleted);
    font-size: 12.5px;
    font-family: var(--font-mono);
    white-space: pre-wrap;
    word-break: break-word;
  }

  /* 排版融入页面: 去掉 frame 主题卡片感, 字号行高沿用正文 */
  .crepe-host :global(.milkdown .ProseMirror) {
    padding: 4px 2px;
    font-size: 15px;
    line-height: 1.85;
    outline: none;
    box-shadow: none;
  }
  .crepe-host :global(.ProseMirror:focus),
  .crepe-host :global(.ProseMirror:focus-visible) { outline: none; box-shadow: none; }

  /* 斜杠菜单（/ 唤起）：与 @ 引用浮层（mention-pop）同一套视觉 —— 紧凑行、surface-raised 底、
     细描边 + popover 阴影、hover/选中用主色，覆盖 Crepe 默认的大号菜单（行高 48px、无边框
     圆角 12px、分组标题大写）。⚠️ 不动它的 position/z-index（floating-ui 负责定位）。
     ⚠️ 顶部 tab 条整条隐藏：Crepe 默认「tab 条 + 下方全量分组」双份渲染，tab 只用于跳转；
        为了和 @ 浮层（无 tab 的单列列表）一致，只留下方紧凑分组列表（h6 分组头足够辨认）。 */
  .crepe-host :global(.milkdown .milkdown-slash-menu) {
    width: 264px;
    overflow: hidden;
    background: var(--color-surface-raised);
    border-radius: var(--radius-md);
    box-shadow: var(--shadow-popover);
    font-size: 13px;
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .tab-group) {
    display: none;
  }
  /* 列表区：与 @ 浮层同款 max-height + 紧凑行（默认 max-height 420px、行 14px padding）。 */
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-groups) {
    max-height: 216px;
    padding: 4px;
    overflow-y: auto;
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group h6) {
    padding: 6px 8px 2px;
    font-size: 11px;
    font-weight: 500;
    line-height: 1.5;
    text-transform: none;
    color: var(--color-text-muted);
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group li) {
    min-width: 0;
    width: 100%;
    gap: 8px;
    padding: 6px 8px;
    font-size: 13px;
    font-weight: 400;
    line-height: 1.5;
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group li svg) {
    width: 16px;
    height: 16px;
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group li > span) {
    font-size: 13px;
    font-weight: 400;
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group li:hover),
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group li.hover) {
    background: var(--color-hover);
  }
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group li.active) {
    background: var(--color-primary-soft);
  }
  /* 分组之间的细分割线：压小一点（默认 1px 全宽）。 */
  .crepe-host :global(.milkdown .milkdown-slash-menu .menu-group + .menu-group::before) {
    margin: 2px 8px;
  }

  /* agent 局部编辑后自动定位到的那段：短暂高亮（2.6 秒后由 revealText 清掉）。
     只影响视图层，不改正文，也不进协同。 */
  .crepe-host :global(.wiki-agent-flash) {
    background: color-mix(in srgb, var(--color-warning) 32%, transparent);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--color-warning) 20%, transparent);
    border-radius: 2px;
  }

  /* 远程协作者的光标 / 选区。
     ⚠️ 这里以前写的是 `.ProseMirror-yjs-caret` —— 那个类在当前版本里**不存在**
        （插件发的是 `-cursor`，名牌塞在它内部的一个裸 `<div>` 里），等于一条样式都没上。
     ⚠️ y-prosemirror 从 1.x 起**包内不再带任何 CSS**（`node_modules/y-prosemirror` 里没有 .css），
        官方那份 style.css 已不随包发布 ⇒ 必须自己写。类名与 DOM 结构见
        `node_modules/y-prosemirror/src/plugins/cursor-plugin.js` 的 defaultCursorBuilder。
     没有样式时的实际表现（2026-10-07 线上双客户端实测真实 DOM）：
        · 名牌 `<div>` 是块级、宽度 = 整段宽 ⇒ 把行内的光标 span **块化**，
          **段落被劈成两行**，后面的正文全被挤走；
        · 光标 span 只有内联的 `border-color`、`border-style` 是 none ⇒ **竖线完全看不见**。 */
  .crepe-host :global(.ProseMirror-yjs-cursor) {
    position: relative;
    margin-left: -1px;
    margin-right: -1px;
    /* 颜色由插件写在内联 style 的 border-color 上，这里只给粗细和线型 */
    border-left: 2px solid;
    border-right: 2px solid;
    word-break: normal;
    pointer-events: none;
  }
  .crepe-host :global(.ProseMirror-yjs-cursor > div) {
    position: absolute;
    top: -1.35em;
    left: -2px;
    padding: 1px 6px;
    border: 1px solid rgba(0, 0, 0, 0.15);
    border-radius: 4px 4px 4px 0;
    /* 底色是插件内联写死的协作者颜色，改不掉。PALETTE 里 #e5c07b / #98c379 / #56b6c2
       都很浅，直接压白字会糊 ⇒ 用一层内阴影把底提亮，再配深色字，八种颜色实测对比度都 ≥5.5。 */
    box-shadow: inset 0 0 0 100px rgba(255, 255, 255, 0.3);
    color: #1a1a1a;
    font-size: 11px;
    font-weight: 500;
    line-height: 1.6;
    white-space: nowrap;
    user-select: none;
    pointer-events: none;
  }
  /* 选区底色由插件写成 rgba(..., 0.44)，**别再叠 opacity**（会重复淡化） */
  .crepe-host :global(.ProseMirror-yjs-selection) {
    border-radius: 2px;
  }

  /* 图片块显示优化:
     1) Crepe 默认 object-fit:cover + 行内 height, 配合 maxHeight 限高会裁切画面;
        改 contain + width:auto, 限高后宽度按比例收缩, 完整显示不裁切。
     2) 缩放手柄默认 4px 且仅 hover 可见, 太隐蔽; 加粗加长, 选中图片时常显。 */
  /* (选择器带 .milkdown 提权, 压过 Crepe 主题同规则) */
  .crepe-host :global(.milkdown .milkdown-image-block > .image-wrapper img) {
    object-fit: contain;
    width: auto;
  }
  .crepe-host :global(.milkdown .milkdown-image-block .image-wrapper .image-resize-handle) {
    height: 6px;
    max-width: 220px;
    bottom: -3px;
    background: var(--crepe-color-primary);
  }
  .crepe-host :global(.milkdown .milkdown-image-block.selected > .image-wrapper .image-resize-handle) {
    opacity: 1;
  }

  /* 附件链接 → 卡片：类型徽章 + 文件名，点击弹 WikiAttachmentPreview。
     徽章底色/描边走类型色，文字仍用 --color-text（保证两套主题下都够对比度）。
     ⚠️ 标记来自 ProseMirror 的 Decoration（脚本里的 attachmentDecoration），落在链接文字外层的
        span 上；**不是**外部往 <a> 写属性 —— 那条路会与 PM 自己的 DOMObserver 互相触发、打死主线程。
     ⚠️ span 与 <a> 的嵌套顺序由 PM 决定，所以两种都写：去掉下划线用 `a:has(> span.wiki-att)`
        和 `span.wiki-att > a` 各覆盖一种。 */
  .crepe-host :global(.ProseMirror a:has(> span.wiki-att)),
  .crepe-host :global(.ProseMirror span.wiki-att > a) {
    text-decoration: none;
  }
  .crepe-host :global(.ProseMirror span.wiki-att) {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    max-width: 100%;
    padding: 2px 10px 2px 6px;
    border: 1px solid color-mix(in srgb, var(--att-color, var(--color-border)) 45%, var(--color-border));
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
    color: var(--color-text);
    font-size: 13px;
    cursor: pointer;
  }
  .crepe-host :global(.ProseMirror span.wiki-att:hover) {
    border-color: var(--color-primary);
    background: var(--color-hover);
  }
  /* 任务引用 chip（Decoration 画的，不进文档模型）。底层是标准链接 `[KEY 标题](/tasks/<key>)`。
     ⚠️ 与文档链接 chip（`.wiki-doclink`）同为**行内** chip，只是描边/底色不同 —— 用户 2026-10-09
     明确「任务 chip 也应该是行内 chip，和文档链接一行，样式不同」。**别再做成块级**（上一版做成
     块级 + 独占一行，用户否掉）。
     ⚠️ Decoration 的 span 可能包在 <a> 外面，`<a>` 的默认链接样式（蓝色下划线）会透出来，
     所以 `span.wiki-tasklink` 和 `span.wiki-tasklink a` 两个选择器都要写。 */
  .crepe-host :global(.ProseMirror span.wiki-tasklink),
  .crepe-host :global(.ProseMirror span.wiki-tasklink a) {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border: 1px solid var(--color-border);
    border-left: 2px solid var(--color-primary);
    border-radius: var(--radius-sm);
    background: var(--color-surface-sunken);
    color: var(--color-text);
    text-decoration: none;
    font-size: 13px;
    line-height: 1.5;
    white-space: nowrap;
  }
  .crepe-host :global(.ProseMirror span.wiki-tasklink:hover),
  .crepe-host :global(.ProseMirror span.wiki-tasklink:hover a) {
    border-color: var(--color-primary);
    background: var(--color-hover);
  }
  /* @人 chip（同样是 Decoration 画的，底层是标准链接 `[@名字](/users/<id>)`）。
     ⚠️ 两个选择器都要写：Decoration 的 span 可能包在 <a> 外面（整个链接都是 mention 时），
     此时 <a> 是它的子元素，浏览器给 <a> 的蓝色下划线会透出来。 */
  .crepe-host :global(.ProseMirror span.wiki-mention),
  .crepe-host :global(.ProseMirror span.wiki-mention a) {
    padding: 1px 6px;
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--color-primary) 14%, transparent);
    color: var(--color-primary-strong);
    text-decoration: none;
  }
  .crepe-host :global(.ProseMirror span.wiki-mention:hover),
  .crepe-host :global(.ProseMirror span.wiki-mention:hover a) {
    background: color-mix(in srgb, var(--color-primary) 24%, transparent);
  }
  /* 站内文档链接：画成「卡片」（有边框，和上面无边框的 @人 chip 区分开）。
     底层是标准链接，这里只是 Decoration 加的 class，不进文档模型。 */
  .crepe-host :global(.ProseMirror span.wiki-doclink),
  .crepe-host :global(.ProseMirror span.wiki-doclink a) {
    padding: 1px 6px;
    border: 1px solid color-mix(in srgb, var(--color-primary) 30%, var(--color-border));
    border-radius: var(--radius-sm);
    background: color-mix(in srgb, var(--color-primary) 8%, transparent);
    color: var(--color-primary-strong);
    text-decoration: none;
  }
  .crepe-host :global(.ProseMirror span.wiki-doclink:hover),
  .crepe-host :global(.ProseMirror span.wiki-doclink:hover a) {
    border-color: var(--color-primary);
    background: color-mix(in srgb, var(--color-primary) 16%, transparent);
  }
  .crepe-host :global(.ProseMirror span.wiki-att)::before {
    flex: none;
    padding: 1px 5px;
    border-radius: 4px;
    background: color-mix(in srgb, var(--att-color, var(--color-text-muted)) 22%, transparent);
    color: var(--color-text);
    font-family: var(--font-mono);
    font-size: 10px;
    font-weight: 500;
  }
  .crepe-host :global(.ProseMirror span.wiki-att-pdf) { --att-color: #e05252; }
  .crepe-host :global(.ProseMirror span.wiki-att-pdf)::before { content: 'PDF'; }
  .crepe-host :global(.ProseMirror span.wiki-att-docx) { --att-color: #3b7dd8; }
  .crepe-host :global(.ProseMirror span.wiki-att-docx)::before { content: 'DOCX'; }
  .crepe-host :global(.ProseMirror span.wiki-att-xlsx) { --att-color: #2f9e6f; }
  .crepe-host :global(.ProseMirror span.wiki-att-xlsx)::before { content: 'XLSX'; }
  .crepe-host :global(.ProseMirror span.wiki-att-html) { --att-color: #c98a1e; }
  .crepe-host :global(.ProseMirror span.wiki-att-html)::before { content: 'HTML'; }
  .crepe-host :global(.ProseMirror span.wiki-att-image) { --att-color: #2f9ea8; }
  .crepe-host :global(.ProseMirror span.wiki-att-image)::before { content: 'IMG'; }
  .crepe-host :global(.ProseMirror span.wiki-att-csv) { --att-color: #1f9e8a; }
  .crepe-host :global(.ProseMirror span.wiki-att-csv)::before { content: 'CSV'; }
  .crepe-host :global(.ProseMirror span.wiki-att-audio) { --att-color: #8a5cd8; }
  .crepe-host :global(.ProseMirror span.wiki-att-audio)::before { content: 'AUDIO'; }
  .crepe-host :global(.ProseMirror span.wiki-att-video) { --att-color: #d8536f; }
  .crepe-host :global(.ProseMirror span.wiki-att-video)::before { content: 'VIDEO'; }
  .crepe-host :global(.ProseMirror span.wiki-att-markdown) { --att-color: #7a6bd8; }
  .crepe-host :global(.ProseMirror span.wiki-att-markdown)::before { content: 'MD'; }
  .crepe-host :global(.ProseMirror span.wiki-att-text)::before { content: 'TXT'; }
  .crepe-host :global(.ProseMirror span.wiki-att-unsupported)::before { content: 'FILE'; }

  /* 音/视频附件：整段就是一条媒体链接时，段落**上方**就地渲染一个块级播放器，
     段落本身降级成一行文件名（居中，同图片说明）。
     ⚠️ 播放器 DOM 来自 Decoration.widget（带 spec.key ⇒ 编辑时复用同一元素、播放不中断）；
        它是 .ProseMirror-widget，PM 已给它 contenteditable=false，原生控件可正常交互。 */
  .crepe-host :global(.ProseMirror .wiki-media-player) {
    position: relative;
    max-width: 100%;
    margin: 10px 0 4px;
  }
  .crepe-host :global(.ProseMirror .wiki-media-player audio) {
    display: block;
    margin: 0 auto;
    width: min(520px, 100%);
    max-width: 100%;
    height: 36px;
  }
  /* 居中靠 `margin: 0 auto`（对替换元素一样有效，与图片块的居中方式一致）。
     width:auto + max-height ⇒ 竖长视频限高后**宽度按比例收缩、不变形**（同图片块那套处理）；
     object-fit:contain 再兜一层 —— 用户拖过宽度之后比例可能不再匹配，绝不拉伸。 */
  .crepe-host :global(.ProseMirror .wiki-media-player video) {
    display: block;
    margin: 0 auto;
    width: auto;
    max-width: min(760px, 100%);
    max-height: 60vh;
    object-fit: contain;
    border-radius: var(--radius-sm);
    background: #000;
  }
  /* 拖宽窄把手：媒体正下方居中的小横条，悬停播放器才显形
     （对应图片块的 .image-resize-handle，同样靠 hover 显隐）。
     ⚠️ 宽度只写在 DOM 上、不落文档 ⇒ 刷新回默认宽度
        （媒体在文档里是链接，没有属性可放宽度；图片能记住是因为它是带 ratio 属性的节点）。 */
  .crepe-host :global(.ProseMirror .wiki-media-resize) {
    position: absolute;
    left: 50%;
    bottom: -5px;
    transform: translateX(-50%);
    width: 100%;
    max-width: 160px;
    height: 5px;
    border-radius: 4px;
    background: var(--color-primary);
    opacity: 0;
    transition: opacity 0.15s;
    cursor: ew-resize;
    touch-action: none;
  }
  .crepe-host :global(.ProseMirror .wiki-media-player:hover .wiki-media-resize),
  .crepe-host :global(.ProseMirror .wiki-media-resize:active) {
    opacity: 0.7;
  }
  .crepe-host.readonly :global(.ProseMirror .wiki-media-resize) {
    display: none;
  }
  /* 播放器右上角的「✕ 删除」（用户 2026-10-05：删除虽然能用回退，但媒体上该有个看得见的入口）。
     位置由 mediaDeleteButton() 在悬停时量 rect 写进来（视频居中 + 宽度可变，CSS 贴 wrapper 角会飘），
     这里只管显隐与造型。
     ⚠️ 藏起来时必须同时 `pointer-events: none`：否则触屏上会留下一个**看不见但能点**的删除钮
        —— ✕ 压在视频上层，用户点视频右上角就静默把视频删了。
        代价是触屏上这个 ✕ 不可达（与仓库里另外三处「悬停才显形」的 ⋮ 同样的已知问题）；
        触屏用户仍可用回退 / Delete 删，行为与加 ✕ 之前一致。 */
  .crepe-host :global(.ProseMirror .wiki-media-del) {
    position: absolute;
    top: 0;
    left: 0;
    width: 24px;
    height: 24px;
    padding: 0;
    display: flex;
    align-items: center;
    justify-content: center;
    border: 0;
    border-radius: 50%;
    background: rgba(0, 0, 0, 0.55);
    color: #fff;
    font-size: 13px;
    line-height: 1;
    cursor: pointer;
    z-index: 2;
    opacity: 0;
    pointer-events: none;
    transition: opacity 0.15s;
  }
  .crepe-host :global(.ProseMirror .wiki-media-player:hover .wiki-media-del),
  .crepe-host :global(.ProseMirror .wiki-media-del:focus-visible) {
    opacity: 1;
    pointer-events: auto;
  }
  .crepe-host :global(.ProseMirror .wiki-media-del:hover) {
    background: var(--color-danger);
  }
  .crepe-host.readonly :global(.ProseMirror .wiki-media-del) {
    display: none;
  }

  .crepe-host :global(.ProseMirror p.wiki-media-caption) {
    margin: 0 0 8px;
    text-align: center;
  }
  /* 覆盖上面那张卡片样式：媒体段落里只留文件名本身，不可点（播放器才是交互入口）。 */
  .crepe-host :global(.ProseMirror p.wiki-media-caption span.wiki-att) {
    padding: 0;
    border: 0;
    background: none;
    color: var(--color-text-muted);
    font-size: 12px;
    cursor: default;
  }
  /* 去掉类型徽章（VIDEO / AUDIO）—— 上面 .wiki-att 的 ::before 画的。
     媒体已经就地播放，类型一眼可见，徽章纯噪音。 */
  .crepe-host :global(.ProseMirror p.wiki-media-caption span.wiki-att)::before {
    display: none;
  }
  .crepe-host :global(.ProseMirror p.wiki-media-caption span.wiki-att:hover) {
    border: 0;
    background: none;
    color: var(--color-text);
  }
  /* 媒体已就地播放 ⇒ 不要再弹「链接 + 编辑/移除」浮层（用户 2026-10-05：改地址没意义、
     删除用回退就行）。浮层 .milkdown-link-preview 由 TooltipProvider append 到 .milkdown
     （= .ProseMirror 的父节点），与正文同级。
     ⚠️ 判据挂在**浮层自己**的 data-wiki-media-link 上（由 markMediaLinkPopups() 按 href 打标），
     **不是** `p.wiki-media-caption:hover` —— 后者要求「鼠标此刻正压在说明行上」，而浮层是
     mousemove 之后 50ms 才由插件显示的：鼠标一离开说明行（滚轮 / 挪到播放器 / 失焦），
     :hover 变假，浮层就露出来了。
     ⚠️ 只作用于音/视频链接 —— 普通附件链接（PDF 等）与普通文字链接的浮层不受影响。 */
  .crepe-host :global(.milkdown .milkdown-link-preview[data-wiki-media-link='1']) {
    display: none !important;
  }

  .upload-hint {
    position: absolute; right: 8px; bottom: 8px; z-index: 3;
    font-size: 12px; color: var(--color-text-muted);
    background: var(--color-surface); border: 1px solid var(--color-border);
    border-radius: var(--radius-sm); padding: 3px 10px;
  }

  /* ---------- 行内批注（标注浮层） ---------- */
  /* 批注入口 icon:inline widget 画在被批注区间末尾,transform 上浮到文字右上角;
     上浮会叠到上方行的下缘,按设计要求用半透明背景,不糊住正文 */
  .crepe-host :global(.ProseMirror span.wiki-annot-icon) {
    display: inline-flex; align-items: center; justify-content: center;
    width: 19px; height: 19px; margin-left: 3px;
    border-radius: 5px;
    background: color-mix(in srgb, var(--color-warning) 32%, transparent);
    color: var(--color-warning);
    cursor: pointer;
    transform: translateY(-0.55em);
    vertical-align: baseline;
  }
  .crepe-host :global(.ProseMirror span.wiki-annot-icon:hover) {
    background: color-mix(in srgb, var(--color-warning) 55%, transparent);
  }
  .crepe-host :global(.ProseMirror span.wiki-annot-icon.resolved) {
    background: color-mix(in srgb, var(--color-success) 20%, transparent);
    color: var(--color-success);
    opacity: 0.7;
  }

  /* 批注浮层:absolute 相对 .editor-wrap,层级高于编辑器内容;top 锚到文本首行顶边,
     translateY(-100% - 6px) 让整个浮层向上展开,落在文本上方。
     视觉对齐 Crepe 自带浮层(工具条/链接浮层):无边框、8px 圆角、纯阴影浮起、紧凑小字号 */
  .annot-composer, .annot-view {
    position: absolute;
    z-index: 30;
    max-width: min(280px, calc(100% - 24px));
    background: var(--color-surface);
    border: none;
    border-radius: 8px;
    box-shadow: var(--shadow-md);
    transform: translateY(calc(-100% - 6px));
  }
  .annot-composer { padding: 8px 10px; display: grid; gap: 6px; }
  .annot-input {
    width: 100%; box-sizing: border-box;
    border: 1px solid var(--color-border); border-radius: 6px;
    background: transparent; color: var(--color-text);
    padding: 4px 6px; font: inherit; font-size: 12.5px; resize: vertical;
  }
  .annot-input:focus { outline: none; border-color: var(--color-primary); }
  .annot-actions { display: flex; justify-content: flex-end; gap: 6px; }
  /* 查看浮层里的操作:icon+文本按钮(解决/恢复/删除),hover 才上色,平时不抢戏 */
  .annot-ops { display: flex; justify-content: flex-end; gap: 2px; }
  .annot-op {
    display: inline-flex; align-items: center; gap: 4px;
    padding: 3px 8px;
    border: none; border-radius: 6px;
    background: transparent; color: var(--color-text-muted);
    font-size: 12px; line-height: 1.4; cursor: pointer;
  }
  .annot-op:hover { background: var(--color-surface-hover, rgba(127, 127, 127, 0.14)); color: var(--color-text); }
  .annot-op.done { color: var(--color-success); }
  .annot-op.danger:hover { background: color-mix(in srgb, var(--color-danger) 14%, transparent); color: var(--color-danger); }
  /* 浮层打开期间的区间「选中态」背景(decoration 模拟):pending=待批注区间, viewing=被查看批注的区间 */
  .crepe-host :global(.ProseMirror span.wiki-annot-pending),
  .crepe-host :global(.ProseMirror span.wiki-annot-viewing) {
    background: color-mix(in srgb, var(--color-primary) 20%, transparent);
    border-radius: 2px;
  }
  .annot-view { padding: 8px 10px; display: grid; gap: 6px; min-width: 200px; }
  .annot-view-head { display: flex; align-items: center; gap: 6px; font-size: 12px; }
  .annot-view-head strong { color: var(--color-text); }
  .annot-time { color: var(--color-text-muted); font-size: 11px; }
  .annot-close {
    margin-left: auto; border: 0; background: transparent; cursor: pointer;
    color: var(--color-text-muted); font-size: 14px; line-height: 1; padding: 0 2px;
  }
  .annot-close:hover { color: var(--color-text); }
  .annot-body { margin: 0; font-size: 12.5px; color: var(--color-text); white-space: pre-wrap; }
</style>
