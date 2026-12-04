<script lang="ts" module>
  export type TourStep = { selector: string; title: string; body: string; placement?: 'right' | 'bottom' | 'top' | 'left' };
</script>

<script lang="ts">
  // 通用镂空遮罩步骤导览:四块遮罩围出镂空高亮锚点,不依赖锚点自身 z-index。
  // 由调用方传入 steps/visible 控制内容与时机,完成或跳过都回调 onFinish(打点由调用方负责)。
  //
  // 测量触发:step 变化 / visible 变 true / window resize / ResizeObserver 观察 anchor 元素 / 延迟重试。
  // 异步 banner 加载、sidebar 折叠/展开、字体加载都会推挤页面——只在 onMount 量一次是不够的。
  //
  // 关键约束:mask 元素本身不能被 ResizeObserver 观察,否则会形成 measure → rect 变 → mask 变 →
  // ResizeObserver 触发 → measure 的无限循环(浏览器疯狂 reflow,UI 卡死)。所以只观察 anchor 元素。
  import { onMount, onDestroy } from 'svelte';

  let { steps, visible, onFinish }: { steps: TourStep[]; visible: boolean; onFinish: () => void } = $props();

  const PAD = 2;
  const TOOLTIP_W = 260;

  let step = $state(0);
  let rect = $state<{ top: number; left: number; width: number; height: number } | null>(null);
  let finishing = $state(false);

  let ro: ResizeObserver | null = null;
  let roAnchor: Element | null = null;
  let retryTimer: ReturnType<typeof setTimeout> | null = null;
  let lastRectKey = ''; // 去重:measure 结果没变化就不更新 rect,避免触发 derived 重算
  let lastScrollY = 0; // 锁住用户手动滚动后,step 切换时不允许 body 位置漂移

  const current = $derived(steps[Math.min(step, steps.length - 1)]);
  const isLast = $derived(step >= steps.length - 1);

  const hole = $derived(rect ? {
    top: rect.top - PAD,
    left: rect.left - PAD,
    right: rect.left + rect.width + PAD,
    bottom: rect.top + rect.height + PAD
  } : null);

  const tooltipStyle = $derived.by(() => {
    if (!hole) return `top: 50%; left: 50%; transform: translate(-50%, -50%); width: ${TOOLTIP_W}px;`;
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let top: number;
    let left: number;
    let position: 'bottom' | 'top' | 'right' | 'left' = current.placement ?? 'bottom';
    // 智能翻位:bottom 放不下就翻到 top(覆盖 panel 上沿)
    const idealTopBottom = hole.bottom + 12;
    const idealTopTop = hole.top - 140; // tooltip 约 140px 高
    if (current.placement === 'bottom' && idealTopBottom + 140 > vh - 12 && idealTopTop > 12) {
      position = 'top'; // 翻到 panel 上方
    }
    if (current.placement === 'top' && hole.top - 140 < 12) {
      position = 'bottom';
    }
    // right/left 同理
    if (position === 'right') {
      left = Math.min(hole.right + 12, vw - TOOLTIP_W - 12);
      top = Math.min(Math.max(hole.top, 12), vh - 160);
    } else if (position === 'left') {
      left = Math.max(hole.left - TOOLTIP_W - 12, 12);
      top = Math.min(Math.max(hole.top, 12), vh - 160);
    } else if (position === 'top') {
      top = Math.max(hole.top - 140, 12);
      left = Math.min(Math.max(hole.left, 12), vw - TOOLTIP_W - 12);
    } else { // bottom
      top = Math.min(hole.bottom + 12, vh - 160);
      left = Math.min(Math.max(hole.left, 12), vw - TOOLTIP_W - 12);
    }
    return `top: ${top}px; left: ${left}px; width: ${TOOLTIP_W}px;`;
  });

  function measure() {
    const el = document.querySelector(current.selector);
    if (!el) { if (rect !== null) rect = null; return; }
    const r = el.getBoundingClientRect();
    const key = `${r.top.toFixed(1)},${r.left.toFixed(1)},${r.width.toFixed(1)},${r.height.toFixed(1)}`;
    if (key === lastRectKey) return; // 位置没实际变化就不更新 —— 避免触发 derived 重算 → mask reflow → ResizeObserver 循环
    lastRectKey = key;
    rect = { top: r.top, left: r.left, width: r.width, height: r.height };
  }

  function observeAnchor() {
    if (!ro) ro = new ResizeObserver(() => measure());
    // 断开旧 anchor,观察新 anchor —— 不同 step 的 anchor 元素不同
    if (roAnchor) ro.unobserve(roAnchor);
    const el = document.querySelector(current.selector);
    if (el) { ro.observe(el); roAnchor = el; }
    else roAnchor = null;
  }

  function scheduleRetry() {
    if (retryTimer) clearTimeout(retryTimer);
    // 150ms / 400ms 各重试一次 —— 覆盖异步 banner 加载、字体加载等延迟布局
    retryTimer = setTimeout(() => { measure(); retryTimer = setTimeout(measure, 250); }, 150);
  }

  function finish() {
    if (finishing) return;
    finishing = true;
    onFinish();
  }

  function next() {
    if (isLast) { finish(); return; }
    step += 1;
  }

  // visible 变化时拦截 wheel/touchmove 事件锁滚动(不用 body overflow:hidden,
  // 因为那样会让 scrollIntoView 静默失败,anchor 滚不进视口)
  function preventScroll(e: Event) { e.preventDefault(); }
  $effect(() => {
    if (visible) {
      // ① 先滚 anchor 到视口中央(sync,不锁 body 才能滚)
      const el = document.querySelector(current.selector);
      if (el) {
        // scrollIntoView 滚的是最近的可滚动祖先(body 或内部容器),
        // behavior:'auto' 同步,避免 smooth 和后续 measure 竞态
        el.scrollIntoView({ block: 'center', behavior: 'auto' });
      }
      // ② 锁用户手动滚动(wheel=鼠标轮, touchmove=移动端)
      window.addEventListener('wheel', preventScroll, { passive: false });
      window.addEventListener('touchmove', preventScroll, { passive: false });
      lastScrollY = window.scrollY;
    } else {
      window.removeEventListener('wheel', preventScroll);
      window.removeEventListener('touchmove', preventScroll);
    }
  });

  // 监听 step 变化 → 重新滚 + 观察新 anchor + 重新测量
  $effect(() => {
    if (visible) { step; lastRectKey = ''; observeAnchor(); measure(); scheduleRetry(); }
  });

  onMount(() => {
    window.addEventListener('resize', measure);
    return () => window.removeEventListener('resize', measure);
  });
  onDestroy(() => {
    if (retryTimer) clearTimeout(retryTimer);
    if (ro) ro.disconnect();
  });
</script>

{#if visible}
  <div class="tour" role="dialog" aria-label="功能导览">
    {#if hole}
      <div class="mask" style={`top: 0; left: 0; right: 0; height: ${Math.max(hole.top, 0)}px;`}></div>
      <div class="mask" style={`top: ${hole.bottom}px; left: 0; right: 0; bottom: 0;`}></div>
      <div class="mask" style={`top: ${Math.max(hole.top, 0)}px; left: 0; width: ${Math.max(hole.left, 0)}px; height: ${hole.bottom - Math.max(hole.top, 0)}px;`}></div>
      <div class="mask" style={`top: ${Math.max(hole.top, 0)}px; left: ${hole.right}px; right: 0; height: ${hole.bottom - Math.max(hole.top, 0)}px;`}></div>
      <div class="spotlight" style={`top: ${hole.top}px; left: ${hole.left}px; width: ${hole.right - hole.left}px; height: ${hole.bottom - hole.top}px;`}></div>
    {:else}
      <div class="mask" style="top: 0; left: 0; right: 0; bottom: 0;"></div>
    {/if}
    <div class="tooltip" style={tooltipStyle}>
      <strong>{current.title}</strong>
      <p>{current.body}</p>
      <div class="tour-foot">
        <span class="dots">{#each steps as _, i}<i class:active={i === step}></i>{/each}</span>
        <span class="spacer"></span>
        <button class="skip" type="button" onclick={finish}>跳过</button>
        <button class="btn btn-primary btn-sm" type="button" onclick={next} disabled={finishing}>{isLast ? '完成' : '下一步'}</button>
      </div>
    </div>
  </div>
{/if}

<style>
  .tour { position: fixed; inset: 0; z-index: 200; pointer-events: none; }
  .mask { position: fixed; background: rgba(15, 23, 42, 0.45); pointer-events: auto; }
  .spotlight {
    position: fixed; pointer-events: none;
    border-radius: var(--radius-sm);
    box-shadow: 0 0 0 2px var(--color-primary, #2563eb);
  }
  .tooltip {
    position: fixed; pointer-events: auto;
    background: var(--color-surface); border: 1px solid var(--color-border);
    border-radius: var(--radius-md); padding: 14px;
    box-shadow: 0 8px 24px rgba(15, 23, 42, 0.18);
    display: grid; gap: 6px;
  }
  .tooltip strong { font-size: 13px; }
  .tooltip p { margin: 0; font-size: 12px; color: var(--color-text-muted); line-height: 1.6; }
  .tour-foot { display: flex; align-items: center; gap: 8px; margin-top: 6px; }
  .dots { display: flex; gap: 4px; }
  .dots i { width: 6px; height: 6px; border-radius: 50%; background: var(--color-border); }
  .dots i.active { background: var(--color-primary, #2563eb); }
  .spacer { flex: 1; }
  .skip {
    border: none; background: none; cursor: pointer; padding: 4px 6px;
    font-size: 12px; color: var(--color-text-muted); border-radius: var(--radius-sm);
  }
  .skip:hover { color: var(--color-text); }
</style>
