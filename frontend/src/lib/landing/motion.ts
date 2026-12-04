// ── 纸张页动效:/landing 与 /docs 共享 ─────────────────────────────────
// 原生 IntersectionObserver + WAAPI(el.animate),不引任何动画库。
// 三约定(与 landing/+page.svelte 文件头注释一致):
//   ① 入场/滚动动效走 el.animate + fill:'backwards',不用「CSS 类门控」——
//      那条路会被 CSS 的「反转过渡按比例缩短时长」吃掉,元素直接瞬现;
//   ② prefers-reduced-motion 时直接 return,元素保持默认的可见态;
//   ③ 没有任何「隐藏态」CSS 规则 —— 动效没跑起来时页面照常显示。
// 第九版起首页已撤掉孔阵逐列扫入与全部循环演算动画：持续动的东西会一直抢注意力。
// 本文件只负责一次性入场/滚动淡入，循环动画不再有。

const MOTION_FROM: Keyframe = { opacity: 0, transform: 'translate3d(0, 16px, 0)' };
const MOTION_TO: Keyframe = { opacity: 1, transform: 'translate3d(0, 0, 0)' };
const MOTION_EASE = 'cubic-bezier(0.25, 1, 0.5, 1)'; // ease-out-quart,与页内其余过渡同一曲线
const MOTION_MS = 620;

/**
 * 初始化纸张页动效:首屏 [data-enter] 阶梯入场、滚动区 [data-reveal] 进视口播放、
 * 导航滚动态通过 onNavScroll 回调(滚过 12px 为 true)。
 * @returns cleanup 函数,组件 onMount 直接 return 它。
 */
export function initPaperMotion(
  root: HTMLElement,
  onNavScroll: (scrolled: boolean) => void
): () => void {
  // ① 尊重系统设置:开了「减少动态效果」就完全不加载动效(元素保持默认的可见态)
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return () => {};

  const started: Animation[] = [];
  // 滚动区「待播」的动画。**必须先于 onScroll 声明** —— onScroll 里要用它做「跳过」兜底。
  const pending = new Map<HTMLElement, Animation>();
  let io: IntersectionObserver | null = null;
  let skipCheckQueued = false;

  // ② 导航滚动态(与入场动效无关,所以放在 try 外面:入场动效挂了,它也该照常工作)
  const onScroll = () => {
    onNavScroll(window.scrollY > 12);

    // ⚠️⚠️ 「跳过」兜底 —— 这一道是必须的,别删:
    //    IntersectionObserver 只在**相交比例跨越阈值**时回调。元素从「视口下方(ratio 0)」
    //    直接跳到「视口上方(ratio 0)」时 ratio 全程为 0,**一次回调都不会有** ——
    //    于是 paused 的动画永远不播,元素**永久 opacity:0,内容看不见**。
    //    触发场景:End 键、拖动滚动条、锚点跳转(#capabilities)、一次性 scrollTo。
    //    (2026-10-03 实测:一次性滚到底 → 7 个元素卡死,就是这一条漏了。)
    //    用 rAF 合并检查,避免滚动过程中反复强制布局。
    if (skipCheckQueued || pending.size === 0) return;
    skipCheckQueued = true;
    requestAnimationFrame(() => {
      skipCheckQueued = false;
      for (const [el, anim] of pending) {
        if (el.getBoundingClientRect().top < 0) {
          // 用户已经滚过它了 —— 不做动画,直接 cancel 回到默认的可见态
          anim.cancel();
          pending.delete(el);
          io?.unobserve(el);
        }
      }
    });
  };
  onScroll();
  window.addEventListener('scroll', onScroll, { passive: true });

  try {
    // ③ 首屏入场。`fill: 'backwards'` 让元素在 delay 期间就保持第一帧(opacity:0),
    //    所以阶梯延迟天然成立 —— 不需要先用类把元素藏起来,也就不存在
    //    「隐藏过渡被反转」那个坑。播完后 fill 不保留,元素回到默认态(hover 不受影响)。
    //    data-delay 属性可以覆盖默认的 i×80ms 阶梯。
    root.querySelectorAll<HTMLElement>('[data-enter]').forEach((el, i) => {
      const delay = el.dataset.delay ? Number(el.dataset.delay) : i * 80;
      started.push(
        el.animate([MOTION_FROM, MOTION_TO], {
          duration: MOTION_MS,
          delay,
          easing: MOTION_EASE,
          fill: 'backwards',
        })
      );
    });

    // ④ 滚动区:先把动画**建好并暂停**(`fill: 'both'` 让元素停在第一帧 = 隐藏),
    //    进视口时再 play()。这样元素在视口外就已经是隐藏态,不会「先可见再淡入」。
    //    阶梯延迟按「同一父元素下的顺序」+70ms,跨父元素不累积。
    const groups = new Map<Element, HTMLElement[]>();
    root.querySelectorAll<HTMLElement>('[data-reveal]').forEach((el) => {
      const parent = el.parentElement;
      if (!parent) return;
      const list = groups.get(parent) ?? [];
      list.push(el);
      groups.set(parent, list);
    });

    //    pending 已在上面(onScroll 之前)声明 —— 滚动兜底要用到它。
    groups.forEach((list) => {
      list.forEach((el, i) => {
        const anim = el.animate([MOTION_FROM, MOTION_TO], {
          duration: MOTION_MS,
          delay: i * 70,
          easing: MOTION_EASE,
          fill: 'both',
        });
        anim.pause();
        // ⚠️ 播完必须 cancel:否则 fill 的最终帧会**一直压着** transform,
        //    图片悬停微缩放(.figure:hover img)就再也不生效了。
        anim.onfinish = () => anim.cancel();
        pending.set(el, anim);
        started.push(anim);
      });
    });

    io = new IntersectionObserver(
      (entries) => {
        for (const entry of entries) {
          if (!entry.isIntersecting) {
            // ⚠️⚠️ 元素被「跳过」了 —— 快速滚动 / End 键 / 拖动滚动条 / 锚点跳转
            //    都会让元素**一次都不与本视口相交**就直接跑到视口上方。
            //    不处理的话动画永远停在 paused,元素**永久 opacity:0,内容看不见**。
            //    这种场景不做动画,直接 cancel 让它回到默认的可见态。
            if (entry.boundingClientRect.top < 0) {
              pending.get(entry.target as HTMLElement)?.cancel();
              io?.unobserve(entry.target);
            }
            continue;
          }
          pending.get(entry.target as HTMLElement)?.play();
          io?.unobserve(entry.target);
        }
      },
      // 底部内收 14%:元素刚露头不触发,等它进到视口下缘之上才开始,避免「擦边闪一下」
      { rootMargin: '0px 0px -14% 0px' }
    );
    pending.forEach((_, el) => io?.observe(el));
  } catch {
    // 动效只是装饰:任何异常都取消全部动画,元素立刻回到默认(可见)态
    for (const anim of started) anim.cancel();
    io?.disconnect();
  }

  return () => {
    for (const anim of started) anim.cancel();
    io?.disconnect();
    window.removeEventListener('scroll', onScroll);
  };
}
