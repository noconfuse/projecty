<script lang="ts">
  interface Props {
    /** 当前页(从 1 开始)。 */
    page: number;
    /** 还有下一页吗 —— 后端返回的 has_more。 */
    hasMore: boolean;
    /** 请求中:两个按钮一起置灰。 */
    loading?: boolean;
    /** 居中(弹窗里的回收站用;页面里靠右)。 */
    center?: boolean;
    /** 翻页回调,参数是目标页码。 */
    onpage: (page: number) => void;
  }

  let { page, hasMore, loading = false, center = false, onpage }: Props = $props();
</script>

<!-- 全仓唯一的分页控件。样式走 components.css 的全局类 .pager / .pager.center / .page-info,
     所以本文件没有 <style> 块,也不需要。
     ⚠️ 只有**真有多页**时才渲染 —— 只有一页时挂一行「第 1 页」加两个灰按钮纯属噪音。
     ⚠️ 页信息属于这里(翻页控件旁边),**不要**再往页头 .meta-row 里塞 —— 页头该回答的是
        「一共多少」,不是「我在第几页」。
     ⚠️ 这里**只回答「第几页」,不再重复总数** —— 总数已由页头(或筛选行的「共 N 条」)说过一次,
        多页时同屏出现两遍是纯重复(2026-10-05 删掉 total / unit 两个 prop)。
     2026-10-04 收口:此前 6 处真翻页各写各的,漂成了 4 套写法(页信息有的在页头、有的在页脚、
     有的哪都没有;单页时有的还渲染)。手抄 6 遍就是它们会漂的原因,所以收成一个组件。 -->
{#if page > 1 || hasMore}
  <div class="pager" class:center>
    <span class="page-info">第 {page} 页</span>
    <button class="btn btn-secondary btn-sm" type="button" disabled={loading || page <= 1} onclick={() => onpage(page - 1)}>上一页</button>
    <button class="btn btn-secondary btn-sm" type="button" disabled={loading || !hasMore} onclick={() => onpage(page + 1)}>下一页</button>
  </div>
{/if}
