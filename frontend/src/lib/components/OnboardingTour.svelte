<script lang="ts">
  // 成员首次登录悬浮导览:仅非超管且 onboarded_at 为空时显示。
  // 完成或跳过都调 POST /me/onboarding/done 打点(幂等),不再出现;重播走 /me/onboarding/reset。
  import Tour, { type TourStep } from './Tour.svelte';
  import { completeOnboarding } from '$lib/api/auth';
  import { meStore } from '$lib/features/auth/me.svelte';

  const steps: TourStep[] = [
    { selector: '.sidebar-nav', title: '从这里开始', body: '工作台汇总你的任务和动态，任务、项目都从这里切换。', placement: 'right' },
    { selector: '.search-trigger', title: '快速找到任何东西', body: '按 ⌘K 全局搜索任务、项目并直接跳转。', placement: 'bottom' },
    { selector: 'a[href="/notifications"]', title: '别错过 @ 和分配', body: '有人给你派任务或提到你时，这里会出现未读提醒。', placement: 'right' },
    { selector: '.user-card', title: '你的账号设置', body: '修改姓名、邮箱和密码，都在这张卡片里。', placement: 'right' }
  ];

  let closed = $state(false);
  const visible = $derived(Boolean(meStore.current) && !meStore.isAdmin && meStore.current?.onboarded_at == null && !closed);

  async function finish() {
    try {
      const res = await completeOnboarding();
      meStore.set(res.data);
    } catch { /* 打点失败不阻塞关闭,下次登录会再提示 */ }
    closed = true;
  }
</script>

<Tour {steps} {visible} onFinish={() => void finish()} />
