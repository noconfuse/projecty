<script lang="ts">
 import { onDestroy, onMount } from 'svelte';
import EmptyState from '$lib/components/EmptyState.svelte';
  import LoadingState from '$lib/components/LoadingState.svelte';
  import PageHeader from '$lib/components/PageHeader.svelte';
  import CreateDepartmentModal from '$lib/components/CreateDepartmentModal.svelte';
 import { getOrgTree, updateDepartment, deleteDepartment } from '$lib/api/departments';
 import { meStore } from '$lib/features/auth/me.svelte';
 import { confirmDialog, promptDialog } from '$lib/features/ui/dialog.svelte';
 import type { DepartmentView, OrgTreeMember } from '$lib/api/types';
 import { toast } from '$lib/features/ui/toast.svelte';

let departments=$state<DepartmentView[]>([]), loading=$state(true);
/** org-tree 返回的全公司直属成员；按 department_id 分桶即可得到每个部门的人数 */
let members=$state<OrgTreeMember[]>([]);
 const roots=$derived(departments.filter(d=>!d.parent_id));
 const children=(id:string)=>departments.filter(d=>d.parent_id===id);
const memberCount=(id:string)=>members.filter(m=>m.department_id===id).length;

/** 管理操作仅对超管可见，服务端仍以 `require_admin` 兜底 —— 与隔壁详情页
 *  `[departmentId]/+page.svelte` 同一套房规（那边早就有，**列表页此前漏了**）。 */
const isAdmin=$derived(meStore.isAdmin);

/** ⚠️ 取数用 `org-tree`（**全公司**，任何登录用户可调），**不是** `listDepartments()`。
 *  这个页面挂在侧栏「工作台」里、**对所有人可见**，它就是「组织架构」页；
 *  而 `listDepartments()` 对非超管只返回自己那棵子树 ⇒ 普通成员看到的是**残缺**视图
 *  （却按「共 N 个部门」呈现，看不出残缺）。**别再换回去。** */
async function load(){try{const tree=(await getOrgTree()).data;departments=tree.departments;members=tree.members}catch(e){toast.error(e instanceof Error?e.message:'部门加载失败')}finally{loading=false}}
 function openModal(){if(!isAdmin)return;window.dispatchEvent(new CustomEvent('create-department:open'))}

 async function edit(d:DepartmentView){
   if(!isAdmin)return;
   const value=await promptDialog({title:'重命名部门',label:'部门名称',initial:d.name});
   if(!value?.trim())return;
   try{const updated=(await updateDepartment(d.id,{name:value.trim()})).data;departments=departments.map(i=>i.id===d.id?updated:i)}
   catch(e){toast.error(e instanceof Error?e.message:'修改部门失败')}
 }
 async function remove(d:DepartmentView){
   if(!isAdmin)return;
   if(!(await confirmDialog({title:'删除部门',message:`确定删除部门"${d.name}"吗?`,confirmLabel:'删除',danger:true})))return;
   try{await deleteDepartment(d.id);departments=departments.filter(i=>i.id!==d.id)}
   catch(e){toast.error(e instanceof Error?e.message:'删除部门失败')}
 }

 function onRefresh(){void load()}
 onMount(()=>{void load();window.addEventListener('departments:refresh',onRefresh)});
 onDestroy(()=>window.removeEventListener('departments:refresh',onRefresh));
</script>

<PageHeader title="部门" description={departments.length ? `共 ${departments.length} 个部门` : '组织架构与部门层级管理'}>
  {#snippet actions()}
    {#if isAdmin}
      <button class="btn btn-primary btn-sm" type="button" onclick={openModal}>＋ 新建部门</button>
    {/if}
  {/snippet}
</PageHeader>

{#if loading}
  <LoadingState label="正在加载…" />
{:else if !departments.length}
  <EmptyState title="还没有部门" icon="folder" actionLabel={isAdmin ? '创建部门' : undefined} onAction={openModal} />
{:else}
  <!-- 两处 .dept-actions 上的 onclick 只是**阻止冒泡**(不让点「编辑/删除」时触发外层
       <a class="dept-row"> 的跳转),它本身不是可点控件 —— 所以给 role="presentation"
       (声明「这里没有控件语义」),而不是 role="button"(错的语义,还会带出
       a11y_interactive_supports_focus)。刻意**不挂 onkeydown**:span 不可聚焦,挂了也是死代码。
       role 是 ARIA 属性、不参与渲染,全仓也没有 [role=...] 属性选择器,所以不可能影响样式。
       2026-10-01 收口。 -->
  <div class="dept-list">
    {#each roots as root (root.id)}
      <a class="dept-row root" href={`/departments/${root.id}`}>
        <span class="dept-main">
          {#if root.path_codes.length > 1}<span class="dept-path">{root.path_codes.slice(0, -1).join(' / ')}</span>{/if}
          <span class="dept-name">{root.name}</span>
        </span>
        <code class="dept-code">{root.code}</code>
        <span class="dept-count">{memberCount(root.id)} 人 · {children(root.id).length} 下级</span>
        <span class="dept-actions" role="presentation" onclick={(e) => e.stopPropagation()}>
          {#if isAdmin}
            <button class="btn btn-sm btn-muted" type="button" onclick={()=>edit(root)}>编辑</button>
            <button class="btn btn-sm btn-danger" type="button" onclick={()=>remove(root)}>删除</button>
          {/if}
        </span>
      </a>
      {#each children(root.id) as child (child.id)}
        <a class="dept-row child" href={`/departments/${child.id}`}>
          <span class="dept-main">
            {#if child.path_codes.length > 1}<span class="dept-path">{child.path_codes.slice(0, -1).join(' / ')}</span>{/if}
            <span class="dept-name">{child.name}</span>
          </span>
          <code class="dept-code">{child.code}</code>
          <span class="dept-count">{memberCount(child.id)} 人</span>
          <span class="dept-actions" role="presentation" onclick={(e) => e.stopPropagation()}>
            {#if isAdmin}
              <button class="btn btn-sm btn-muted" type="button" onclick={()=>edit(child)}>编辑</button>
              <button class="btn btn-sm btn-danger" type="button" onclick={()=>remove(child)}>删除</button>
            {/if}
          </span>
        </a>
      {/each}
    {/each}
  </div>
{/if}

<CreateDepartmentModal />

<style>
  .dept-list{border-top:1px solid var(--color-border-weak)}
  .dept-row{display:grid;grid-template-columns:minmax(0,1fr) auto auto auto;align-items:center;gap:12px;padding:11px 14px;border-bottom:1px solid var(--color-border-weak);text-decoration:none;color:var(--color-text);transition:background-color var(--transition-fast)}
  .dept-row:hover{background:var(--color-hover)}
  .dept-row.child{padding-left:38px}
  .dept-row.child .dept-actions{grid-column:4}
  .dept-main{display:flex;align-items:baseline;gap:8px;min-width:0}
  .dept-name{font-weight:500;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .dept-path{color:var(--color-text-muted);font-size:11px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
  .dept-code{font-family:var(--font-mono);font-size:12px;color:var(--color-text-muted);font-weight:400}
  .dept-count{color:var(--color-text-muted);font-size:12px}
  .dept-actions{display:flex;gap:4px}

  @media(max-width:640px){
    .dept-row{grid-template-columns:minmax(0,1fr) auto;row-gap:6px}
    .dept-count{display:none}
    .dept-row .dept-actions{grid-column:2}
    .dept-row.child .dept-actions{grid-column:2}
    .dept-path{display:none}
  }
</style>
