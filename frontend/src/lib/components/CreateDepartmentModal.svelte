<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import ModalSheet from '$lib/components/ModalSheet.svelte';
  import Dropdown from '$lib/components/Dropdown.svelte';
  import { listDepartments, createDepartment } from '$lib/api/departments';
  import type { DepartmentView } from '$lib/api/types';
  import { toast, toastErr } from '$lib/features/ui/toast.svelte';

  let isOpen = $state(false);
  let name = $state('');
  let code = $state('');
  let parentId = $state('');
  let saving = $state(false);
  let departments = $state<DepartmentView[]>([]);

  async function open() {
    isOpen = true;
    name = ''; code = ''; parentId = '';
    try { departments = (await listDepartments()).data.items; } catch { /* 静默 */ }
  }
  function close() { isOpen = false; }

  function onOpenRequest() { open(); }

  // Esc 关闭已收口到 ModalSheet.svelte,这里只管「被谁打开」
  onMount(() => {
    window.addEventListener('create-department:open', onOpenRequest);
  });
  onDestroy(() => {
    window.removeEventListener('create-department:open', onOpenRequest);
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    if (!name.trim() || !code.trim()) {
      toast.error('部门名称与编码不能为空');
      return;
    }
    saving = true;
    try {
      const d = await createDepartment({ name: name.trim(), code: code.trim(), parent_id: parentId || null });
      toast.success(`部门 ${d.data.code} 创建成功`);
      close();
      // 触发列表刷新
      window.dispatchEvent(new CustomEvent('departments:refresh'));
    } catch (e) {
      toastErr(e, '新增部门失败');
    } finally {
      saving = false;
    }
  }
</script>

<ModalSheet open={isOpen} title="新建部门" onClose={close} onSubmit={submit}>
  {#snippet body()}
    <div class="form-grid">
      <label><span>部门名称</span><input class="field" bind:value={name} placeholder="如 前端组" /></label>
      <label><span>部门编码</span><input class="field" bind:value={code} placeholder="如 FE" /></label>
      <label class="full"><span>上级部门</span>
        <Dropdown
          value={parentId}
          options={[
            { value: '', label: '顶级部门' },
            ...departments.map((department) => ({ value: department.id, label: `${department.name}（${department.code}）` }))
          ]}
          ariaLabel="上级部门"
          class="boxed"
          onselect={(value) => (parentId = value)}
        />
      </label>
    </div>
  {/snippet}

  {#snippet foot()}
    <button class="btn btn-secondary" type="button" onclick={close}>取消</button>
    <button class="btn btn-primary" type="submit" disabled={saving}>{saving ? '保存中…' : '创建部门'}</button>
  {/snippet}
</ModalSheet>

<style>
  /* 模态外壳(scrim / 卡片 / 标题栏 / 底栏)已收口到 ModalSheet.svelte */

</style>
