<script lang="ts">
  import Dropdown from '$lib/components/Dropdown.svelte';
  import Avatar from '$lib/components/Avatar.svelte';
  import type { ProjectMember } from '$lib/api/types';
  import { activeMembers } from '$lib/features/task-permissions';

  interface Props {
    value: string | null;
    members: ProjectMember[];
    onchange: (value: string | null) => void;
    ariaLabel?: string;
    disabled?: boolean;
    // 面板右对齐(属性面板等右对齐值区域适用)
    align?: 'left' | 'right';
    class?: string;
  }

  let { value, members, onchange, ariaLabel = '选择负责人', disabled = false, align = 'left', class: className = '' }: Props = $props();

  // ⚠️ 已选中的那个要查**全量** members：任务可能指派给一个后来被移出项目的人，
  //    用过滤后的列表去查就连名字都显示不出来了（会退化成「未分配」）。
  const selected = $derived(members.find((member) => member.user_id === value) ?? null);
  // 候选列表滤掉已移除的成员（后端返回已撤销行是给审计用的，消费方自己滤）。
  const candidates = $derived(activeMembers(members));
</script>

<Dropdown
  value={value ?? ''}
  options={candidates.map((member) => ({ value: member.user_id, label: member.display_name }))}
  placeholder="未分配"
  {ariaLabel}
  disabled={disabled}
  {align}
  class={className}
  onselect={(id) => onchange(id === '' ? null : id)}
>
  {#snippet trigger({ option })}
    {#if selected}<Avatar name={selected.display_name} />{/if}
    <span class="member-name" class:empty={!selected}>{option?.label ?? '未分配'}</span>
  {/snippet}
  {#snippet option({ option, selected: isSelected })}
    <Avatar name={option.label ?? '?'} />
    <span class="member-name">{option.label}</span>
  {/snippet}
</Dropdown>

<style>
  .member-name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .member-name.empty { color: var(--color-text-muted); }
</style>
