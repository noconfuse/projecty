---
name: Projecty 朴捷
description: 早期计算输出文化 —— 深炭连续打印纸上的打孔卡档案,琥珀色只做信号
colors:
  signal-amber: "#e9a13b"
  signal-amber-bright: "#f2b45c"
  signal-amber-soft: "rgba(233,161,59,.14)"
  carbon-paper: "#101418"
  carbon-surface: "#171c23"
  carbon-raised: "#1d232b"
  carbon-line: "#2b323c"
  carbon-line-strong: "#3a424e"
  carbon-line-weak: "#232931"
  ink-cream: "#ece7d8"
  ink-cream-dim: "#c9c4b4"
  ink-cream-faint: "#91938a"
  card-cream: "#efe7d3"
  card-ink: "#1e2320"
  card-ink-dim: "#45483f"
  card-ink-faint: "#6b6a5e"
  card-rule: "rgba(30,35,32,.16)"
  hover-wash: "rgba(255,255,255,.05)"
typography:
  display:
    fontFamily: "'PJ Display', -apple-system, BlinkMacSystemFont, 'PingFang SC', system-ui, sans-serif"
    fontSize: "clamp(38px, 5.8vw, 68px)"
    fontWeight: 900
    lineHeight: 1.1
    letterSpacing: "-0.01em"
  headline:
    fontFamily: "'PJ Display', -apple-system, BlinkMacSystemFont, 'PingFang SC', system-ui, sans-serif"
    fontSize: "clamp(23px, 2.6vw, 32px)"
    fontWeight: 700
  stencil:
    fontFamily: "'PJ Stencil', 'SF Mono', Menlo, monospace"
    fontSize: "1.04em"
    fontWeight: 900
    letterSpacing: "0.03em"
  body:
    fontFamily: "-apple-system, BlinkMacSystemFont, 'Segoe UI', 'PingFang SC', 'HarmonyOS Sans SC', 'MiSans', 'Hiragino Sans GB', 'Microsoft YaHei', system-ui, sans-serif"
    fontSize: "15px"
    lineHeight: 1.78
  label:
    fontFamily: "'SF Mono', 'SFMono-Regular', 'Cascadia Code', 'JetBrains Mono', Menlo, monospace"
    fontSize: "11px"
    letterSpacing: "0.12em"
    fontFeature: "\"tnum\""
rounded:
  punch: "1px"
  control: "3px"
  frame: "4px"
spacing:
  gutter: "24px"
components:
  button-primary:
    backgroundColor: "{colors.signal-amber}"
    textColor: "{colors.card-ink}"
    rounded: "{rounded.control}"
    padding: "8px 16px"
  button-primary-hover:
    backgroundColor: "{colors.signal-amber-bright}"
  button-primary-lg:
    padding: "12px 24px"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.card-ink}"
    rounded: "{rounded.control}"
    padding: "8px 16px"
  card-punch:
    backgroundColor: "{colors.card-cream}"
    textColor: "{colors.card-ink}"
    rounded: "0"
    padding: "34px 48px"
---

# Design System: Projecty 朴捷

## Overview

**Creative North Star: "The Machine-Room Printout"(机房打印输出)**

整个视觉世界是一条从行式打印机上持续吐出的深色连续打印纸:两侧是固定齿孔带,分节之间是撕纸缝,纸面上浮着一层全页噪点;奶油色的打孔卡一头一尾各一张,左上切角、卡顶印着 FORM/CARD NO. 档案编号,首屏那张的 80×12 孔阵用 5×7 点阵拼出 PROJECTY。这个世界里每一样东西都有工业原型——编号是档案语义(分节 CARD 01-04、图注 PRINT 01-04 带 SRC 归因、规格行 LOG 01-04),拉丁大字是模板喷印(stencil),琥珀色是工业报警/信号灯的联想。

美学立场是「材质即氛围」:不靠光晕、渐变、网格背景制造层次,层次全部来自纸与墨的材质对比、碳面色调阶梯和三档发丝线。语言上事实胜于宣称(产品原则 3):图注归因、行打日志编号、真实截图,取代形容词堆砌。已确认的视觉拒绝:靛蓝 SaaS 配色(#5e6ad2 整套换掉)、径向光晕、紫色渐变、霓虹描边、投影。

当前作用范围:营销落地页 `/landing`(固定暗色,不随应用主题开关)与应用内部界面现已同属本世界 —— 2026-10-04 应用令牌完成换色(碳面中性色 + 琥珀主色,warning 挪向红橙避让),靛蓝体系已退场;应用侧不引入打孔/齿孔等营销材质,仅共享色彩身份。

**Key Characteristics:**
- 深炭蓝纸面 + 奶油打孔卡的双材质对撞,所有颜色带色相,无纯灰纯黑
- 打孔卡切角、齿孔带、撕纸缝、孔阵点阵 —— 只用这个世界的原生材料做装饰
- 琥珀信号色只标记两样东西:动作(按钮)和档案编号
- 等宽字体是材质而非风格:档案编号、行号、图注、事实行
- WAAPI 驱动的打孔扫入与阶梯淡入,元素首帧即隐藏态,无 CSS 类门控

## Colors

调色板是一组带色相的深色碳面 + 一套奶油纸墨,中间用一个琥珀信号色贯穿。

### Primary
- **Signal Amber(信号琥珀)** (#e9a13b): 唯一的信号色。只出现在两处——可执行动作(主按钮)和档案编号(CARD/PRINT 编号、图注序号)。工业报警灯的联想是刻意的,稀有性就是它的语义。
- **Signal Amber Bright(亮琥珀)** (#f2b45c): 主按钮 hover 态与琥珀文字在碳面上的可读性变体。
- **Signal Amber Soft(琥珀薄层)** (rgba(233,161,59,.14)): 琥珀元素的衬底薄层,不作独立色块使用。

### Neutral(碳面纸)
- **Carbon Paper(碳黑纸)** (#101418): 页面底色,深炭偏蓝的打印纸面。
- **Carbon Surface / Raised(碳面中层 / 浮层)** (#171c23 / #1d232b): 通栏色带(如 agent 规格区)与浮起材质的两级阶梯。
- **Carbon Line 三档发丝线** (#2b323c / #3a424e / #232931): 常规、加强(hover)、弱化三个强度的 1px 边线,深度的主要表达手段。
- **Ink Cream(奶油墨)** (#ece7d8): 碳面上的主文字色,暖白偏奶油,不是纯白。
- **Ink Cream Dim / Faint** (#c9c4b4 / #91938a): 次级与弱化文字。

### Neutral(卡片纸)
- **Card Cream(卡片奶油)** (#efe7d3): 打孔卡的纸色,首屏 hero 卡与收尾 RUN 卡的材质主体。
- **Card Ink(卡上墨)** (#1e2320): 卡面主文字与打孔点的墨色,也是琥珀按钮上的文字色。
- **Card Ink Dim / Faint** (#45483f / #6b6a5e): 卡上次级与弱化文字。
- **Card Rule(卡面分隔线)** (rgba(30,35,32,.16)): 卡内发丝线。
- **Hover Wash(悬浮薄层)** (rgba(255,255,255,.05)): 碳面上导航等元素的 hover 衬底。

### Named Rules
**The One Signal Rule(单一信号规则).** 琥珀是唯一的信号色,任何一屏出现的面积应克制;本世界不使用 success / warning / danger 等语义色,信息分级靠面积和字重,不靠新色相。

**The Ink-on-Amber Rule(琥珀上必为墨).** 琥珀底上永远放 Card Ink(#1e2320)墨色文字,不放灰字或白字——信号灯的面上刻的是铭牌,不是粉笔字。

## Typography

**Display Font:** PJ Display(思源黑体 Noto Sans SC 900/700 的自托管子集,541 字形,各 ~36KB),回退系统栈
**Body Font:** 系统栈(-apple-system / PingFang SC / system-ui)
**Label/Mono Font:** SF Mono / Cascadia Code / JetBrains Mono / Menlo 等宽栈
**Stencil Font:** PJ Stencil(Big Shoulders Stencil 900,latin 子集,14KB),仅用于 AI AGENT、RUN 两个拉丁大字

**Character:** 展示面是极粗的黑体(900)压出工业印刷的重量感;等宽体不是装饰风格而是这个世界的原生书写材料——档案编号、行打行号、图注全部由它承载;模板喷印字体只给两个拉丁单词,像用漏字板喷在纸面上的标记。

### Hierarchy
- **Display** (900, clamp(38px, 5.8vw, 68px), 行高 1.1, 字距 -0.01em, text-wrap: balance): 首屏主标题,仅一处。
- **Headline** (700, clamp(23px, 2.6vw, 32px)): 分节标题 h2,与 mono 琥珀编号组成分节头。
- **Stencil** (900, 1.04em, 字距 0.03em;RUN 处为 clamp(72px, 11vw, 128px)): 模板喷印拉丁大字,只用于 AI AGENT / RUN。
- **Body** (常规字重, 15px / 行高 1.78;分节引言 14.5px / 1.72;规格值 13.5px / 1.65): 长文与说明,行宽收敛在 620-640px 以内。
- **Label** (等宽, 10.5-11.5px, 字距 0.1-0.18em, tabular-nums): 档案编号(CARD NO.)、行号(LOG 01)、图注(PRINT 01 · SRC)、事实行。

### 字体子集化管线(扩字符必读)

PJ Display 是**按本页文案子集化**的产物:新增展示文案若超出字符集,会回退成系统字体、粗细不一。需要扩字符时走管线重新子集化,不要改文案糊弄:

1. 字符集来源:现有 `pj-display-900.woff2` 的 cmap(900/700 同集) ∪ 新增展示文案字符 —— 现有子集本身就是最可靠的文案字符记录,比手收 copy.txt 不易漏。
2. 子集化:Google Fonts `css2?family=Noto+Sans+SC:wght@{900;700}&text=<urlencode(字符集)>` 服务端子集(现代 UA 取 woff2;`text=` 时返回单个 @font-face)。2026-10 实测 GitHub raw 源字体在本网下载不可用,本地 pyftsubset 管线废弃,改用此方式后 206 字形、每个 ~23KB(text= 返回的是可变字体,需再用 fontTools instancer 钉成目标字重)。
3. 校验:fontTools 打开产物,断言字符集全覆盖后再覆盖 `frontend/static/fonts/`(900/700 同集同版,字形一致)。
4. `@font-face` 用 `font-display: swap`,并在 `<svelte:head>` 里 preload 三个文件(crossorigin)。PJ Stencil 直接用 Big Shoulders Stencil v4 latin 900 官方 woff2,不做二次子集。

### Named Rules
**The Subset Rule(子集规则).** 展示字体是子集,扩字符只能重新跑管线;改文案迁就字符集等于让内容给字体让路,禁止。

**The Mono-Is-Material Rule(等宽即材质).** 等宽栈只承载档案语义:编号、行号、图注、事实行、英文落款。中文标签**永远不套等宽栈**——中文会回退到苹方,等宽对它不起作用,只会把字号压小(+page.svelte 1093 行实测注释)。

## Layout

页面是一条 max-width 1120px 的内容带,两侧各 24px 固定齿孔带(`radial-gradient` 4px 孔,#141a21 底)模拟连续打印纸;视口窄于 1160px 时齿孔带让位(内容快顶到两缘时纸边是浪费)。所有分节共享 24px 水平安全距,纵向节奏为 96 / 84 / 72px 的分节留白,窄屏(<720px)收敛为 64 / 32px。

能力区(.caps)用 1fr / 1.7fr 的图文网格左右交替,第一块为整宽图 + 260px/1fr 的标题-正文分列;Agent 规格区是通栏色块(上下发丝线),内部规格表为 64px 行号 + 96px 标签 + 1fr 值的三列网格;索引区为 auto-fit minmax(220px, 1fr) 的四列清单。断点三档:1160px(齿孔带让位)、900px(图文与规格区收单列)、720px(导航链接隐藏、LOG 行号与图注 SRC 归因让位、卡顶系列名隐藏)。

## Elevation & Depth

本系统**不使用投影**(box-shadow):纸不会投影。深度由三件事表达——碳面色调阶梯(bg → surface → raised)、三档强度的 1px 发丝线(常规 / hover 加强 / 弱化)、以及材质并置(奶油卡压在碳黑纸面上)。唯一的背景效果是导航滚动态的 82% 不透明度 + blur(14px) 毛玻璃。按钮 hover 的 `0 0 0 1px` 墨环是描边等价物,不是投影。

### Named Rules
**The Flat Paper Rule(平纸规则).** 任何卡片、图框、色块都不加投影;需要「浮起」时,用更亮一档的 surface 色或更强的发丝线表达。交互态的升起感只允许 1px 级位移(按钮 hover translateY(-1px))和边线加强。

## Shapes

形态语言是工业纸件的近直角几何:圆角刻度只有三档——打孔点 1px、按钮等控件 3px、图框 4px,没有更大的圆角。打孔卡不做圆角,而是左上 26px 切角(`clip-path: polygon(26px 0, ...)`),这是整张卡最强的剪影识别。装饰性几何全部来自世界的原生材料:两侧齿孔带的 4px 圆孔、分节之间的撕纸缝、80×12 孔阵的方孔(孔内 5×7 点阵拼字)、全页 feTurbulence 噪点层(opacity .04,fixed)。

## Components

### Buttons
信号按钮,触觉上短促而确定(全部过渡 200ms)。
- **Shape:** 近直角小圆角(3px)
- **Primary:** Signal Amber 底 + Card Ink 墨色文字(padding 8px 16px,14px / 600;大号 12px 24px / 15px)
- **Hover / Active:** hover 底色转亮琥珀 + translateY(-1px) + 1px 墨环;active 回位,不持续浮起
- **Ghost:** 只出现在奶油卡上,透明底 + 墨色描边(rgba(30,35,32,.38)) + 墨色文字

### Punch Card(打孔卡)
本世界的签名容器,首屏与收尾各一张。
- **Corner Style:** 左上 26px 切角,无圆角
- **Background:** Card Cream(#efe7d3)
- **Border / Shadow:** 无;靠材质对比浮出碳面
- **Internal Padding:** 34-48px(窄屏 26-32px)
- **卡顶档案条:** mono 10.5px / 字距 0.18em 的三栏编号(FORM 编号 · 系列名 · CARD NO.),窄屏隐藏中间栏

### Punch Grid(孔阵)
80 列 × 12 行的方孔网格(gap 4px,孔 aspect-ratio 1,圆角 1px),未打孔为 13% 墨色,打孔点为实心 Card Ink;5×7 点阵拼出 PROJECTY。入场时 80 列从左到右以 12ms/列 扫入(单孔 90ms linear),模拟打孔机逐列读卡,标题在扫程中段淡入。

### Figure / Print(图证框)
真实产品截图的档案装裱。
- **Corner Style:** 4px 圆角 + 1px 常规发丝线,无投影
- **Hover:** 边线转强 + 图 scale(1.008),700ms
- **图注:** mono 11px 三件套——琥珀 PRINT 编号 + 说明 + 右对齐 SRC 归因(窄屏 SRC 让位)

### Section Head(分节头)
顶部一条发丝线(padding 22px,下间距 46px),下接 mono 琥珀编号(CARD 01-04,11.5px / 字距 0.16em / tabular-nums)+ Headline 级 h2 + 14.5px 弱化引言(max-width 640px)。编号是纯编号,不带 eyebrow 短语。

### Spec Rows(行打规格表)
Agent 通栏色带内的三列网格(64px 行号 / 96px 标签 / 1fr 值,行距 15px,行间弱化发丝线)。LOG 行号是 mono 10.5px 弱化色,刻意不强调——序列承载信息,不做装饰。中文标签保持 13px 系统栈(见 The Mono-Is-Material Rule)。

### Navigation
sticky 顶栏,默认透明;滚动后 82% 不透明碳面 + blur(14px) + 底部弱化发丝线。链接 13px,hover 衬 Hover Wash。窄于 720px 隐藏链接区,只留标识与主按钮。

## Do's and Don'ts

### Do:
- **Do** 把琥珀留给动作与档案编号;需要强调时先加字重、再加面积,最后才考虑色。
- **Do** 档案字段统一用等宽栈 + tabular-nums + 0.1-0.18em 字距,编号保持纯编号语义。
- **Do** 图注带上 SRC 归因,截图用真实产品界面——事实胜于宣称。
- **Do** 动效走 WAAPI `fill: 'backwards'`(首屏阶梯)/ `fill: 'both'` + IntersectionObserver(滚动 reveal),播完 cancel;系统开减少动态效果时 JS 直接 return。
- **Do** 改展示文案后重跑字体子集化管线(见 Typography 节),并核对 preload 清单。
- **Do** 窄屏走查时检查伪元素溢出:超宽装饰伪元素不在 element.children 里,遍历子节点找不到真凶;容器必须 overflow:hidden。

### Don't:
- **Don't** 加任何投影(box-shadow);浮起感用色调阶梯和发丝线。
- **Don't** 在琥珀底上放灰色或白色文字;只用 Card Ink。
- **Don't** 给中文标签套等宽栈——它只会回退苹方并压小字号。
- **Don't** 用 CSS 类门控隐藏态做入场动效:首帧必可见,反转过渡按已进行比例缩短时长(实测 620ms × 2% ≈ 12ms),元素直接瞬现。这是结构性死路,已删除过一次,别再加回来。
- **Don't** 用光晕、渐变、网格背景制造氛围;氛围由纸材质(噪点、齿孔、撕缝)承担。
- **Don't** 在本世界撒语义色(success / warning / danger);琥珀是唯一信号。
