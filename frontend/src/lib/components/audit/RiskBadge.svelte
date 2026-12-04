<script lang="ts" module>
  import type { RiskFlag, RiskLevel } from '$lib/api/types';

  /** 展示用等级：后端四级 + none（未命中任何规则）。 */
  export type RiskDisplayLevel = RiskLevel | 'none';

  /** 风险颜色: 供 badge 组件消费, 不引入运行时 CSS. */
  export const riskPalette: Record<RiskDisplayLevel, { bg: string; fg: string; label: string }> = {
    critical: { bg: 'rgba(235, 87, 87, 0.24)',   fg: 'var(--color-danger)',   label: '严重' },
    high:     { bg: 'rgba(224, 108, 79, 0.24)', fg: 'var(--color-warning)',  label: '高' },
    medium:   { bg: 'rgba(221, 211, 79, 0.20)', fg: '#ddd34f',               label: '中' },
    low:      { bg: 'var(--color-primary-soft)', fg: 'var(--color-primary-strong)', label: '低' },
    none:     { bg: 'transparent',              fg: 'var(--color-text-muted)', label: '—' },
  };

  /** 一条日志的展示等级 = 后端 risk_flags 里的最高等级（docs/14 §5.5：前端不再自行计算规则）。 */
  export function maxRiskLevel(flags: RiskFlag[] | undefined | null): RiskDisplayLevel {
    if (!flags?.length) return 'none';
    if (flags.some((f) => f.level === 'critical')) return 'critical';
    if (flags.some((f) => f.level === 'high')) return 'high';
    if (flags.some((f) => f.level === 'medium')) return 'medium';
    return 'low';
  }
</script>

<script lang="ts">
  let { level, compact = false }: { level: RiskDisplayLevel; compact?: boolean } = $props();
  const palette = $derived(riskPalette[level]);
</script>

{#if level !== 'none'}
  <span
    class="risk-badge"
    class:compact
    class:critical={level === 'critical'}
    class:high={level === 'high'}
    class:medium={level === 'medium'}
    class:low={level === 'low'}
    style={`background:${palette.bg};color:${palette.fg}`}
  >
    {#if compact}●{:else}{palette.label}{/if}
  </span>
{:else}
  {#if !compact}<span class="risk-badge none">—</span>{:else}<span class="risk-dot"></span>{/if}
{/if}

<style>
  .risk-badge {
    display: inline-flex;
    align-items: center;
    padding: 1px 7px;
    border-radius: var(--radius-sm);
    font-family: var(--font-ui);
    font-size: 11px;
    font-weight: 500;
    white-space: nowrap;
    text-transform: uppercase;
    letter-spacing: 0.04em;
    line-height: 1.4;
  }
  .risk-badge.compact { padding: 1px 5px; font-size: 10px; }
  .risk-badge.critical { border: 1px solid rgba(235, 87, 87, 0.4); }
  .risk-badge.high     { border: 1px solid rgba(224, 108, 79, 0.4); }
  .risk-badge.medium   { border: 1px solid rgba(221, 211, 79, 0.35); }
  .risk-badge.low      { border: 1px solid rgba(233, 161, 59, 0.4); }
  .risk-badge.none     { color: var(--color-text-muted); opacity: 0.6; }
  .risk-dot {
    display: inline-block; width: 6px; height: 6px; border-radius: 999px;
    background: var(--color-text-muted); opacity: 0.35;
  }
</style>
