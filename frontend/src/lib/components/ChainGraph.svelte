<script lang="ts">
	import type { ProjectDependencyEdge, ProjectStatus, TaskView } from '$lib/api/types';
	import { chainStageName, layerChainTasks } from '$lib/features/chain-topology';
	import Icon from './icons/Icon.svelte';

	// 分层拓扑树:深度列 + 同列并行分支纵排 + SVG 依赖连线。
	// 详情页 ChainSteps 展开态和项目概览页迷你树(compact)共用。
	const {
		members,
		edges,
		statuses,
		currentTaskKey,
		compact = false
	}: {
		members: TaskView[];
		edges: ProjectDependencyEdge[];
		statuses: ProjectStatus[];
		currentTaskKey?: string;
		compact?: boolean;
	} = $props();

	const NODE_W = $derived(compact ? 92 : 124);
	const NODE_H = $derived(compact ? 24 : 32);
	const GAP_X = $derived(compact ? 24 : 36);
	const GAP_Y = $derived(compact ? 8 : 14);
	const PAD = $derived(compact ? 4 : 6);

	const layout = $derived.by(() => {
		const { nodes, links } = layerChainTasks(members, edges);
		const topo = [...nodes].sort(
			(a, b) => a.depth - b.depth || a.task.task_number - b.task.task_number
		);
		const seqOf = new Map(topo.map((n, i) => [n.task.task_key, i + 1]));
		const byDepth = new Map<number, typeof topo>();
		for (const n of topo) byDepth.set(n.depth, [...(byDepth.get(n.depth) ?? []), n]);
		const cols = [...byDepth.keys()].sort((a, b) => a - b);
		const rows = Math.max(...[...byDepth.values()].map((list) => list.length), 1);
		const posOf = new Map<string, { x: number; y: number }>();
		for (const [col, list] of byDepth)
			list.forEach((n, row) =>
				posOf.set(n.task.task_key, {
					x: PAD + col * (NODE_W + GAP_X),
					y: PAD + row * (NODE_H + GAP_Y)
				})
			);
		const lines: { d: string; fromKey: string; toKey: string }[] = [];
		for (const l of links) {
			const a = posOf.get(l.from);
			const b = posOf.get(l.to);
			if (!a || !b) continue;
			const x1 = a.x + NODE_W;
			const y1 = a.y + NODE_H / 2;
			const x2 = b.x;
			const y2 = b.y + NODE_H / 2;
			const mx = (x1 + x2) / 2;
			lines.push({ d: `M ${x1} ${y1} C ${mx} ${y1}, ${mx} ${y2}, ${x2} ${y2}`, fromKey: l.from, toKey: l.to });
		}
		return {
			w: PAD * 2 + cols.length * NODE_W + Math.max(cols.length - 1, 0) * GAP_X,
			h: PAD * 2 + rows * NODE_H + Math.max(rows - 1, 0) * GAP_Y,
			topo,
			seqOf,
			posOf,
			lines
		};
	});

	function isDone(key: string): boolean {
		const t = members.find((m) => m.task_key === key);
		return !!t && statuses.find((s) => s.id === t.status_id)?.category === 'done';
	}
</script>

<div class="chain-graph" class:compact style="width:{layout.w}px;height:{layout.h}px">
	<svg class="edges" width={layout.w} height={layout.h} viewBox="0 0 {layout.w} {layout.h}" aria-hidden="true">
		{#each layout.lines as l (l.fromKey + '→' + l.toKey)}
			<path d={l.d} class="edge" class:edge-done={isDone(l.fromKey)} />
		{/each}
	</svg>
	{#each layout.topo as n (n.task.task_key)}
		{@const pos = layout.posOf.get(n.task.task_key)!}
		{@const done = isDone(n.task.task_key)}
		<a
			class="node"
			class:node-done={done}
			class:current={currentTaskKey === n.task.task_key}
			href="/tasks/{n.task.task_key}"
			title="{n.task.task_key} · {n.task.title}{n.task.assignee_name ? ` · ${n.task.assignee_name}` : ''}"
			style="left:{pos.x}px;top:{pos.y}px;width:{NODE_W}px;height:{NODE_H}px"
		>
			<span class="dot" class:done>{#if done}<Icon name="check" size={12} />{:else}{layout.seqOf.get(n.task.task_key)}{/if}</span>
			<span class="stage">{chainStageName(n.task)}</span>
		</a>
	{/each}
</div>

<style>
	.chain-graph {
		position: relative;
		flex-shrink: 0;
	}
	.edges {
		position: absolute;
		inset: 0;
		overflow: visible;
	}
	.edge {
		stroke: var(--color-border, #e2e8f0);
		stroke-width: 1.5;
		fill: none;
	}
	.edge-done {
		stroke: var(--color-success, #16a34a);
	}
	.node {
		position: absolute;
		display: inline-flex;
		align-items: center;
		gap: 6px;
		padding: 0 9px 0 5px;
		border-radius: 9px;
		border: 1px solid var(--color-border, #e2e8f0);
		background: var(--color-surface, #fff);
		color: var(--color-text-secondary, #475569);
		text-decoration: none;
		transition: all 0.15s;
		overflow: hidden;
	}
	.node:hover {
		border-color: var(--color-primary, #2563eb);
	}
	.node.current {
		border-color: var(--color-primary, #2563eb);
		background: color-mix(in srgb, var(--color-primary, #2563eb) 10%, transparent);
		box-shadow: 0 0 0 1px var(--color-primary, #2563eb);
	}
	.dot {
		width: 18px;
		height: 18px;
		flex-shrink: 0;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		border-radius: 50%;
		border: 1.5px solid var(--color-text-muted, #94a3b8);
		color: var(--color-text-muted, #94a3b8);
		font-size: 10px;
		font-weight: 600;
		font-family: inherit;
	}
	.node.current .dot {
		border-color: var(--color-primary, #2563eb);
		color: var(--color-primary, #2563eb);
	}
	.dot.done {
		background: var(--color-success, #16a34a);
		border-color: var(--color-success, #16a34a);
		color: #fff;
	}
	.stage {
		font-size: 12px;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.compact .stage {
		font-size: 11px;
	}
	.compact .dot {
		width: 16px;
		height: 16px;
		font-size: 9px;
	}
	.node-done:not(.current) {
		background: var(--color-surface-sunken, #f8fafc);
	}
</style>
