<script lang="ts">
  // 品牌标记:全站唯一的 logo 出口(2026-10-02 定案)。
  //
  // 标记 = 「朴」的极简骨架(木 + 一点),画在 32 网格上、方块底 rx=8(即 --radius-md 的比例)。
  // 定案前是两处各写各的:侧栏一个方块字母 P、落地页一个方块汉字 朴 ——
  // 尺寸(24 / 28)与配色(浅底深字 / 主色底白字)都不一致,而且全站没有 favicon。
  //
  // 两种色调:
  //   solid = 主色底 + 白字 —— 对外用(登录页 / 落地页 / favicon)
  //   soft  = 浅主色底 + 主色字 —— 侧栏用,保持安静,不跟正文抢注意力
  //
  // 文字尺寸全部由 size 推导,所以调用方只传一个 size 就得到成比例的锁定组合。
  // 品牌名约定:**朴捷为主名、Projecty 为英文副名**(技术标识如包名/仓库名不动)。
  let {
    size = 24,
    name = true,
    english = false,
    tone = 'solid',
    layout = 'inline',
  }: {
    size?: number;
    name?: boolean;
    english?: boolean;
    tone?: 'solid' | 'soft';
    layout?: 'inline' | 'stack';
  } = $props();
</script>

<span class="brand-mark" class:stack={layout === 'stack'} data-tone={tone} style:--mark-size="{size}px">
  <svg class="mark" viewBox="0 0 32 32" aria-hidden="true" focusable="false">
    <rect class="tile" width="32" height="32" rx="8" />
    <g class="glyph">
      <path d="M12.75 8V24.5" />
      <path d="M7 13.5H18.5" />
      <path d="M12.75 14.8L6.6 21.5" />
      <path d="M12.75 14.8L18.9 21.5" />
    </g>
    <circle class="dot" cx="23" cy="11.8" r="2.65" />
  </svg>
  {#if name || english}
    <span class="text">
      {#if name}<span class="name">朴捷</span>{/if}
      {#if english}<span class="english">Projecty</span>{/if}
    </span>
  {/if}
</span>

<style>
  .brand-mark { display: inline-flex; align-items: center; gap: calc(var(--mark-size) * .38); }
  .brand-mark.stack { flex-direction: column; gap: calc(var(--mark-size) * .26); }
  .mark { display: block; flex: none; width: var(--mark-size); height: var(--mark-size); }
  .glyph { fill: none; stroke-width: 2.6; stroke-linecap: round; stroke-linejoin: round; }
  .text { display: flex; align-items: baseline; gap: .45em; }
  .stack .text { flex-direction: column; align-items: center; gap: .18em; }
  .name { font-size: calc(var(--mark-size) * .58); font-weight: 600; line-height: 1.1; letter-spacing: -.01em; color: var(--color-text); }
  .english { font-size: max(11px, calc(var(--mark-size) * .42)); font-weight: 500; letter-spacing: .08em; color: var(--color-text-muted); }
  .brand-mark[data-tone='solid'] .tile { fill: var(--color-primary); }
  .brand-mark[data-tone='solid'] .glyph { stroke: #fff; }
  .brand-mark[data-tone='solid'] .dot { fill: #fff; }
  .brand-mark[data-tone='soft'] .tile { fill: var(--color-primary-soft); }
  .brand-mark[data-tone='soft'] .glyph { stroke: var(--color-primary-strong); }
  .brand-mark[data-tone='soft'] .dot { fill: var(--color-primary-strong); }
</style>
