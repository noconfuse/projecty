<!--
  营销落地页。**刻意不在 (app) 组里** —— 它不套 AppShell、不需要登录、不碰任何业务数据,
  只负责讲清楚「朴捷是什么」。产品本身的首页是总览(/dashboard),`/` 会重定向过去。

  为什么从 `/` 搬走(2026-10-02):它原来挂在 routes/+page.svelte,而那是 (app) 组**外面**的路径,
  于是 (app)/+layout.svelte 那道登录检查根本轮不到它 —— 任何人打开 `/` 看到的都是营销页,
  不是自己的总览。docs/07 §2 的路由树里,`(app)/+page.svelte` 本来写的就是「首页:我的任务、参与项目、近期日志」,
  也就是总览;这次是把 `/` 改回设计意图,不是新增功能。

  2026-10-02 第二版重写(内容 + 视觉)。改了什么、为什么:
  · 事实错误两处 —— 原文写「14 个 Tool」,实际 mcp-adapter/src/tools.rs 注册了 41 个;
    导航有「价格」锚点、按钮写「申请试用」,但这是单公司内部系统(docs/01 决策 1),
    没有定价页、没有注册入口,点进去是登录框,访客无账号可注册。已删掉价格锚点,
    CTA 改为「登录」,并在末段说清「没有账号请联系管理员开通」。
  · 文案标点 —— 原文 19 处用半角逗号 `, `,全角 `，` 0 处,还有「了吗?」半角问号。
    中文正文里混半角标点是用户一眼能看出来的低级问题,已全部改成全角。
  · 去掉紫色渐变文字和 11 个装饰性 emoji。emoji 本身不是问题(审计页的「操作」列
    就在用 🔄✨✏️ 这类语义 emoji,audit/+page.svelte:171-177),问题是落地页这几个
    —— 📋 代表「多视图」、👥 代表「权限」—— 只做装饰、不承载信息,是最典型的生成痕迹。
  · 内容换血 —— 原来 4 张卡片讲「多视图 / 权限 / 搜索 / 评论」,这四样换成 JIRA 或飞书的
    截图毫无违和感。产品真正独有的是风险异常检测、审计归因、文档任务联动、可配置流转规则,
    一条都没提。现在按「真正独有能力」重排,并把原来那 4 条降级成文末的能力清单。
  · 补真实界面截图。原来整页零截图,卖项目管理工具却不给看界面。4 张图来自真实运行的系统
    (见 static/screenshots/ 的说明)。
  · 强制暗色 —— 产品默认暗色,但用户可以把主题切成亮色。落地页是固定品牌形象,
    不跟着应用的主题开关走,否则亮色主题下会配着 4 张暗色截图。见 .landing 的令牌覆盖。

  2026-10-03 第三版(视觉 + 动效)。起因是用户反馈「缺少高级感,也没有任何动效」。
  定案方向:杂志编辑感 + 克制动效 + 首屏保留居中。改了什么、为什么:
  · 排版从「安全档」拉到编辑档 —— h1 提到 clamp(36,5.6vw,66) 并在标记里断行。
    ⚠️ 字重只敢用到 600 —— PingFang SC 最粗只到 Semibold(600),写 700 不会更粗,
    所以「粗细对比」只能靠字号和字距,不能靠 font-weight。(第四版已通过自托管字体解决)
  · 引入编号 + 分节线体系:section 顶部实线 + mono 编号,4 张图统一进 <figure> 带 mono 图注。
  · 图片框不用投影 —— tokens.css:50 写着「卡片一律不用投影」,而且「圆角 + 通用阴影」
    是设计技能明确点名的反模式。
  · 动效:入场淡入上浮 + 阶梯错开、滚动进视口触发一次、导航滚动后收边、图片悬停微缩放。
    缓动一律 ease-out-quart(cubic-bezier(.25,1,.5,1)),时长 ≤700ms,只动 transform / opacity。
    ⚠️ 三条安全约定:
      ① **入场/滚动动效走 WAAPI(el.animate),不用 CSS 类门控**;
      ② prefers-reduced-motion: reduce 时 JS 直接 return,完全不加载动效;
      ③ 页面里**没有任何 CSS 隐藏规则**,元素默认态就是最终态(可见) ——
         动效没跑起来时内容照常显示,不会白屏。
    ⚠️ 为什么从「CSS 类门控」改成 WAAPI(2026-10-03 实测坐实,**别再改回去**):
      原方案是「JS 加 .motion 让元素先隐藏 → 隔两帧加 .is-in 淡入」,实测**元素直接瞬现**。
      原因是 CSS Transitions 对「反转过渡」**按已进行的比例缩短时长**:隐藏过渡才走了
      2%,反转时长 = 620ms × 2% ≈ 12ms,视觉上等于瞬现。
      根因是结构性的:用类**触发**隐藏态,元素首帧必然是可见的(1),那个 1→0 的过渡
      必然发生、也必然被反转 —— 这条路本身走不通。
      正解是让元素的**首帧就是隐藏态**:WAAPI 的 `fill: 'backwards'` 在 delay 期间就按
      第一帧渲染,不依赖任何类、也不需要隔帧技巧。滚动区用 `fill: 'both'` + `pause()`,
      进视口再 `play()`,同理(并在播完时 cancel,免得 fill 值压住 hover 的 transform)。

  2026-10-03 第四版(视觉世界观重写,impeccable 设计技能主导)。起因同第三版:「太老套,没有高级感」。
  定案方向:**早期计算输出文化** —— 整页是一条深色连续打印纸(两侧齿孔带、撕纸 perforation 接缝、
  全页纸面噪点),首屏与收尾各一张奶油色打孔卡(左上切角、FORM/CARD NO. 档案编号、
  80×12 孔阵用 5×7 点阵拼出 PROJECTY)。编号体系全部换成档案语义:
  分节 CARD 01-04(第五版扩到 06)、图注 PRINT 01-04(带 SRC 归因字段)、规格行 LOG 01-04。
  琥珀色(#e9a13b)只做信号:按钮、编号 —— 工业报警/信号色的联想是刻意的。改了什么、为什么:
  · 字体 —— 第三版「PingFang SC 最粗只到 Semibold」的天花板这次正面解决:
    自托管两个子集化字体,全部放 static/fonts/,构建期产物,运行时零外部依赖:
      PJ Display = Noto Sans SC 900/700(按本页文案子集化到 206 字形、每个 ~23KB),
      用于 h1 / h2 / h3 展示面;
      PJ Stencil = Big Shoulders Stencil 900(latin,14KB),用于 AI AGENT / RUN 两个
      拉丁大字 —— 模板喷印(stencil)是这个世界的原生材质。
    @font-face 用 font-display: swap,并在 <svelte:head> 里 preload 三个文件。
    ⚠️ 这一步推翻了第三版「不引 Web 字体」的约束 —— 约束的本意是「不依赖外部 CDN」
    (docs/01 决策 12),自托管 + 子集化之后照样成立。
    ⚠️ 改文案时注意:PJ Display 是**子集**,新增展示文字若超出字符集会回退成系统字体、
    粗细不一。需要扩字符时改 /tmp 管线重新子集化(见 DESIGN.md),不要直接换文案糊弄。
  · 配色换掉整套靛蓝(#5e6ad2):深炭蓝纸面(#101418) + 奶油卡(#efe7d3) + 琥珀信号色,
    全部带色相,无纯灰纯黑;琥珀按钮上不放灰字,配墨色文字。
  · 删掉 kicker「项目管理 × AI Agent」(设计技能 craft-floor 的 ban 项:kicker/eyebrow);
    删掉首屏径向光晕和细网格(氛围交给纸材质,不靠光效);噪点保留并升级为全页 fixed 一层。
    ⚠️ 第三版窄屏横向溢出的教训仍然成立并继续适用:当时真凶是「图片框背后径向光」伪元素
    (宽度 min(1080px,122vw))居中后两侧溢出 84px,被 body overflow-x:hidden 静默裁掉。
    本版已删除那些伪元素,但如果以后再加回超宽装饰伪元素,容器必须 overflow:hidden,
    且排查时**别只遍历 element.children** —— 伪元素不在里面,会漏掉真凶。
  · 动效在第三版 WAAPI 架构上只加两处:
      ① data-enter 支持 data-delay 属性覆盖默认的 i×80ms 阶梯;
      ② 孔阵列动画 —— 80 列从左到右 12ms/列扫入(总扫程约 1.1s),模拟打孔机逐列读卡,
         标题在扫程中段淡入。同样走 fill:'backwards',不引入任何类门控,三条安全约定原样保留。
  · 刻意**没有**做的:
    - 不加紫色渐变 / 毛玻璃 / 霓虹描边 / box-shadow 投影 —— 都是设计技能点名的 AI 反模式。
    - 不撒语义色(success / warning / danger 一个没用)。琥珀只有一个色相,靠面积和字重分级。
  · ⚠️ 本页是全仓**唯一**处理 prefers-reduced-motion 的地方(其余部分没有,属已知缺口,
    未在本轮改动范围内)。

  2026-10-17 第五版(内容):
  · 起因:docs/22《设计理念与实体构成》成文后,落地页要把产品设计理念讲出来,
    不能只讲功能卡片。新增 CARD 03「产品约定」区(#philosophy):四张 RULE 卡,
    每卡 = 标题 + 主张 + 实时演算演示 + docs/22 原文注解;原 CARD 03-05 顺延为 04-06,
    导航加锚点。
  · 修订(同日,评审反馈):定名「产品约定」、编号 PRIN→RULE —— 「约定/规定」带
    「请遵循」语义,引导用户照此使用,比描述性的「理念」更贴切(h2 本就是
    「先立四条规定」);LOOP 01 重画为链主角版(链上任务走满四格生命周期 →
    依赖箭头点亮 → 下一张任务卡解除阻塞,链本身是视觉主体,不再只是任务卡
    跑看板);RULE 04 从内部设计腔改为用户收益向「模板给骨架,不给剧本」。
  · 演示用 CSS keyframes 自循环动画画迷你产品界面,不用录屏 GIF:
    位图录屏与打印纸世界观冲突(材质断裂、不可检索、不可随主题改色);
    循环动画的 0% 帧即一张可读的静态图,天然没有「隐藏态反转」陷阱;
    冻结走页尾统一 @media reduce 块(0.01ms/1 次、fill:none 回基态),零 JS。
    WAAPI 三约定只管入场/滚动动效,循环动画是演示内容本体,两者不冲突。
  · 字体子集随新文案从 172 扩到 206 字形(h2/h3 走 PJ Display,演示 DOM 内中文
    走系统字体不占子集)。

  2026-11-07 第七版(第七次重排:文本 → 界面)。用户:「文本太多了,期望更多的 UI 表达」。
  · 字数盘点:原正文 ≈1,700 字,其中「产品约定」832、「产品能力」458 —— 两段占八成,
    而全页产品界面只有 4 张截图,首屏一张都没有。
  · 首屏:打孔卡降为「标题的载体」,看板界面(PRINT 01)从卡下沿破出 ——
    z-index 让界面钻到卡下面,上沿被卡盖住,滚动时滑出来。原独立 .shot 节并掉。
  · 能力区:四块统一「截图 + 引线标注(pin)」,锚点是按截图实测坐标摆的;
    散文 458 → ~140 字,每块只留一句主张。第四块(Agent)缩成一条入口带,展开交给 /assistant。
  · 约定区:每卡「主张段 + 脚注」两层压成一句,关键细节并入演算图内的图注
    (d1-legend / d2-d3-d4-note)—— 832 → ~360 字,信息不丢,只是跟着图走。
  · 部署区:规格清单(deploySpecs,~200 字)换成内网拓扑图 + 一句商业条款;
    朴捷助手画在边界外,顺势把人带到独立页。
  · 朴捷助手独立成 /assistant 页(导航第一项),本页只留入口带。
  · ⚠️ 字体子集:PJ Display 按三页(landing / docs / assistant)展示文案重切,
    管线见 scripts/build-display-font.py —— 改 h1/h2/h3 后要重跑。

  2026-10-18 第六版(结构拆分):落地页瘦身,文档能力独立成 /docs 页。
  · 起因:用户反馈「内容太多,太乱」,且文档是下一阶段加强重点,值得单独讲。
  · 合并:原 CARD 02「AI Agent」通栏 band 撤掉,规格表并入 CARD 01 尾部作第四块
    —— Agent 能力本就受本人权限与审计约束,「真正管得住 AI 的部分」这个 h2 盖得住。
  · 删除:CARD 04「其余能力」清单(24 条通用功能 —— 第二版把它们从主卡降级成
    清单的理由,正是这次拿掉的理由;通用能力交给使用手册目录去讲)。
  · 重编号:CARD 01 能力 / 02 约定 / 03 部署 / 04 实景;nav 删 #agent 锚点、
    加 /docs 外链;产品约定区尾部加 DOC 01 入口卡(h3「文档不是记录的终点」
    与 /docs 页 h1「文档是执行的起点」前后半句呼应,路标不占 CARD 编号)。
    ⚠️ 2026-11-10:上面「前后半句呼应」已作废 —— 用户否定「文档是起点」,
    /docs h1 改「执行照文档走」(文档驱动 = 依据与约束);此处仅保留历史记录。
    ⚠️ 2026-11-10 再改(用户拍板 B 方案):/docs 降格为「产品能力」下的功能详情页,
      nav 里删掉「文档」平级项,能力区尾部加 #cap-docs 路标;/docs 自身取消纸卡 hero、
      主 slogan、CARD 编号与尾卡 CTA。第六版的「加 /docs 外链」此后只指页内路标,
      不再指主导航。
  · 共享:纸张基底样式与入场/滚动动效抽到 $lib/landing/paper.css 与 motion.ts,
    两页共用(特异性纪律见 paper.css 文件头);孔阵动画只有本页用,留在组件内。

  2026-11-09 第八版(减法:留白 / 去重复 / 去部署区)。用户四条反馈:
  · 首屏纸卡紧贴截图太挤:撤掉「界面从卡下沿破出」的负 margin 叠压,改成卡与图之间
    留一段碳面透气(36px),截图略收窄于卡片 —— 卡是卡、图是图,不再像粘在一起。
  · CARD 01 两张审计截图(异常事件 / 审计列表)同源重复、字又密:撤掉「审计列表」
    那一整块,两条主张并到一张「异常事件」图下方;PRINT 04 顺延为 03。
    ⚠️ 两条 h3 原文全部保留 —— PJ Display 是子集字体,改展示文案要重跑
    scripts/build-display-font.py,本轮不碰。
  · CARD 02 四条规定太挤:列宽、卡内边距、栅格间距、行高整体放大,演算框内边距同步;
    section-sub 已删 —— 四条规则本身把话说完,不再另写引导句。
  · 删掉 CARD 03「单公司内部部署」整节(内网部署信息在首屏 desc / facts 与尾卡下载入口
    已经说清);CARD 04 实景顺延为 CARD 03,nav 与 /docs、/assistant 的「部署」锚点
    一并撤掉,hero facts 与实景注释里的试用包链接改为直链。
  · ⚠️ 页内锚点:#deploy 当年随整节删除。2026-11-16 恢复 CARD 03,2026-11-17 改成和
    CARD 01/02 一致的**章节**(去掉重复的纸卡壳):标题现为「自己部署 · 社区版永久免费」,入口挪到首屏
    「获取部署」按钮点它跳本锚点。两种获取方式并列 —— 阿里云 ACR 公开镜像(docker pull,固定地址,
    已实测匿名可拉 latest / v2026.11.16)、    本站离线包(七牛云公网直链写死为默认,VITE_IMAGE_DOWNLOAD_URL 可覆盖换 CDN)。
    两条都写死 ⇒ HAS_DEPLOY 恒为真,整卡恒显示(2026-11-17 用户要官网开箱显示两条)。
    旧的「下载试用包」链路(VITE_TRIAL_DOWNLOAD_URL + /api/v1/public/trial/download + 计数
    + /assistant 按钮)2026-11-17 全链路删除 —— 试用包计数是当前网站不需要的运营数据,
    对外下载只有上面两种正式获取方式。2026-11-21 D5 取消 30 天试用：无证书即社区版，永久可用。
  · 2026-11-20 同日再改：部署入口先挂公众号二维码软门槛；随后用户要求把直链、
    ACR pull 命令一并去掉 —— CARD 03 现在只留二维码，获取方式全部由公众号承接。
    VITE_IMAGE_DOWNLOAD_URL 的注入链(build.sh / Dockerfile)保留，页面不使用。

  ⚠️ 页内链接约定:品牌 logo 指回 /landing(不是 /,否则一点就跳走);
  「进入工作台 / 登录」一律指 /dashboard 或 /login,登录页登录成功后会把人送到 /dashboard。
  2026-11-09 第九版(整体重写:一屏一件事)。用户:「几乎全是文字,而且散落在各个地方」。
  · 量出来的根因(含用户纠正):页面自身 118 个中文文本节点 + 27 处档案编号小字,
    更重要的是 **3 张整页 UI 截图里还有 145 行 / 852 字**(OCR 实测:
    kanban 76 行 337 字、anomalies 27 行 301 字、project-health 42 行 214 字)。
    截图里的字缩到 1000px 宽后只有 9~11px,读不清也不承载信息,是「乱」的主因。
    ⚠️ 教训:统计文字密度时**截图里的字必须算进去**,只数 DOM 会得出完全错误的结论。
  · 改动:① 整页 UI 截图全撤,首屏只留一张裁掉侧栏/工具栏的看板局部(870×440,
    337→173 字),能力区三张图换成纯 CSS 数字特写(零截图文字);
    ② CARD/PRINT/RULE/LOOP/DEMO/SRC/FORM 等 27 处档案编号全部删除;
    ③ 字号 14 档 → 6 档(12/14/16/24/44/72),最小 12px,间距走 8pt;
    ④ 四张规定卡改成「一次一条」的演示台,右侧纯图形、图形内零文字,
    同屏文字块 24 → 3;⑤ DEMO 卡区整段删除,压成收尾卡一行联系方式;
    ⑥ 新增主张屏(整屏奶油,纯排版 + 三个大数字),与深炭屏形成明度交替。
  · 删孔阵逐列扫入动画与 4 组自循环 LOOP 演算 —— 持续动的东西会一直抢注意力;
    只保留共享 motion.ts 的一次性入场淡入,reduced-motion 由它统一处理。
  · ⚠️ 字体:PJ Display 是按四页 h1/h2/h3 裁的 206 字形子集,本版所有展示字
    **沿用原文**(首屏 h1、能力区 3 个 h3、规定区 4 个 h3、尾卡 h2),
    主张屏大字走 PJ Stencil 数字 + 系统字体中文,不引入新字形,无需重跑
    frontend/scripts/build-display-font.py。
  · 无障碍:演示台按钮 tab 可达、← → / Home / End 切换并跟随焦点、
    aria-pressed + aria-label、44px 触控、focus-visible 2px 琥珀描边;
    奶油卡墨字 ≈12:1、深炭区正文 ≈10:1,均过 WCAG AA。


  2026-11-09 第十版(世界观回归 + impeccable 构图法)。用户连续否定第八、九版:
  「几乎全是文字,散落各处」→ 第九版我按「减字」把内容抽空,又被否:「这就是你的审美
  和设计?」「太大众了,我原来的首屏逐字打印也被你整没了」。装 impeccable skill 后重做。
  · 根因复盘:第九版把「减法」理解成删内容,连**品牌世界观一起删了** —— 深炭打印纸、
    齿孔带、撕纸缝、奶油打孔卡、FORM/CARD NO 档案行、80×12 点阵 PROJECTY 的
    **逐列打出动画**(用户口中的「逐字打印」)、PRINT/SRC 图注、琥珀信号色,全部清光,
    只剩一张居中大卡 + 大色块硬切,于是变成谁都能做的通用 SaaS 页。
    ⚠️ 教训:独特品牌资产不是「噪点」,删掉它换来的简洁 = 大众化。减的是**字数与层级混乱**,
    不是世界观。统计文字密度时截图里的字必须算进去(第八版已记,仍适用)。
  · 恢复:① 首屏打孔卡 + 卡顶档案行 + 80 列孔阵由打印头从左往右逐列打出 PROJECTY
    (12ms/列 × 80,linear 不减速——机器不减速);② 新增标题**逐字打出**([data-type],
    每字 58ms,SSR 输出完整文本,WAAPI fill:backwards 叠加,不影响 SEO / 无 JS);
    ③ 两动作连成一次「打印」编排,不循环、不常驻,reduced-motion 直接 return;
    ④ 齿孔 / grain / 撕纸缝 / 打孔卡 / 编号体系全部复用共享 paper.css,不重复实现。
  · 主视觉(用户选定「真实截图但只取局部放大」):从 4 张真实截图各裁一块局部特写
    (detail-*.png, OCR 6~37 字),放大 1.5~2 倍放进带 PRINT 编号 + SRC 归因的图证框。
    证据可读,而不是整页 UI 缩成一片 9px 灰噪点。
  · 构图纪律(impeccable: arrange / bolder / typeset / critique):
    - 一屏一个焦点(首屏 = 打孔卡本身),整块一屏内完整可见,不再被下一屏横切;
    - 统一左对齐轴 .wrap 1120,**不居中一切**(第九版全居中 = AI slop);
    - 非对称 1.15:0.85 左文案 / 右局部特写;紧密成组(8~16px)+ 组间发丝线(36px);
    - 疏密交替:密的能力三行、规定 2×2 ↔ 松的撕纸缝过渡,取消深炭/奶油整屏硬切;
    - 字号 6 档(10 / 11 / 15 / 16 / 24 / 72),最小 10px 仅档案编号;正文 16px/1.7;
    - 4pt 间距基准;琥珀只给动作与编号(One Signal Rule);平纸规则,无投影无渐变。
  · 删掉第九版的占位符式元素:三个米色数字方块、空心方块「演示台」、整屏奶油主张屏、
    DEMO 卡区;四条规定改回紧凑 2×2 成组卡片。
  · ⚠️ 字体:PJ Display 278 字形子集,本版所有展示文案沿用**已覆盖**的原文
    (h1、能力区 3 个 h3、规定区 4 个 h3、尾卡 h2),新增的中文只出现在正文/图注
    (系统字体),无需重跑 frontend/scripts/build-display-font.py。
    RUN 改用 PJ Display 900 —— 此前用模板喷印字体放大后 N 看着像乱码。
  · 无障碍:逐字 span 由 h1 的 aria-label 统一朗读(内部 aria-hidden);孔阵 aria-hidden;
    局部图均有 alt;reduced-motion 全量冻结且元素默认可见;奶油卡墨字 ≈12:1。


  2026-11-09 第十一版(按用户五点反馈改第十版,世界观与签名动作全部保留)。
  · 口径:hero-facts「兼容 Claude / Cursor」不成立 —— 代码里不是「适配某两个客户端」,
    而是 **标准 MCP 接入**(docs/17、19、manual/06:任何支持 MCP 的客户端配适配器),
    外加 **朴捷助手**(在 MCP 之上自动拉起 Agent)。改为
    「内网部署 · 标准 MCP 接入 · 人机同一份审计」;meta description 同步改成同一口径,
    不再写「Claude、Cursor 这类 Agent 就能…」。
  · 首屏:删掉右侧 detail-task-card 局部特写(只截一张任务卡确实奇怪)。
    首屏**不放任何产品截图**,回到纯打孔卡:标题逐字打出 + 底部 80 列逐列打出 PROJECTY;
    右栏换成印刷校验条(竖排队号 / 条码 / 印章),纯版式零件,不是内容也不是占位符。
  · 第二屏:唯一一张真实截图放到 capabilities 开头 —— kanban-board.png 完整项目看板
    (PRINT 01 / SRC 实例实拍),首帧可见不挂 data-reveal。
  · 三条能力证据:detail-*.png 全部撤掉,改成 **CSS 自绘界面示意**,每条 ≤ 6 段文字
    (① 一条高等级命中 + 趋势柱 ② 两行 WEB/MCP 审计日志 ③ 11 项任务 + 进度条 + 工时偏差)。
    图注从「SRC 实例实拍」改为「SRC 界面示意」—— 不是截图就不能标实拍。
  · 四条规定:2×2 田字格 → **一行一条、左文右图奇偶左右交替**,
    大编号 + 小档案号一大一小、图区偶数行错位 18px、行距不等 = 顿挫感;
    四张配图(原 LOOP 演算 gif)全部 CSS 纯图形自绘、图内零文字:
    ① 四列看板 + 卡片 ② 三条互不对齐的轨道 ③ 闸门 + 交接单 ④ 虚线骨架 → 实心块。
  · 顺带修掉第十版遗留:窄屏首屏局部图入场发灰、图注 SRC 被挤掉(图已删,自然消失)、
    768px 卡片超一屏(右侧图删掉后卡片变矮)。
  · ⚠️ 字体:所有 PJ Display 展示字沿用已覆盖的原文;新增文字只在正文/图注/示意图
    (系统字体),无需重跑 frontend/scripts/build-display-font.py。
  · 素材:只剩 kanban-board.png 一张截图在用;4 张 detail-*.png 已从 static/screenshots/ 清理。

  2026-11-09 第十二版(按用户三条反馈修第十一版)。
  · 首屏:删掉右侧局部图后,栅格仍是「1fr + 92px 校验条」的左重右轻,
    右半张卡空着、重心偏左。改成卡内内容居中:hero-grid 收成单列、文案/按钮/说明居中,
    印刷校验条改为相对 .hero-card 绝对定位的纸边标记,不再占布局列。
    逐字打出 + 80 列逐列扫入、左上切角、档案行两端对齐、孔阵说明两端对齐全部保留 ——
    居中针对的是**内容**,不是把打孔卡的非对称版式零件也抹平
    (第九版「全居中 = AI slop」的教训仍适用)。
  · 第二屏看板图:原 kanban-board.png(870×440) 是旧视口截的,只拍到三列且放大后发虚。
    用本地 5173 服务 + 演示账号带登录态,1600×1000 @2x 重截 /projects/PJ/tasks?view=board,
    裁掉侧栏与工具栏只留四列看板(待处理 / 进行中 / 评审中 / 已完成),输出 1840×927 @2x。
    页面 width/height 与 alt 同步;图注仍标「SRC 实例实拍」。
  · 动效回归:第九版把四条规定区的 4 组 CSS 自循环演算当成「持续抢注意力」删掉,
    第十一版又换成静态纯图形,用户明确指出「之前的一些动效做的还不错」。本版给
    ① 四列看板 ② 三条轨道 ③ 闸门交接单 ④ 模板骨架 全部补回自循环 CSS 动画,
    0% / 100% 帧即当前静态可读基态,只动 transform / opacity / 少量描边与底色,
    周期 6~8s 且彼此错开;冻结走共享 paper.css 的统一 @media reduce 块(0.01ms / 1 次),零 JS。
    ⚠️ 澄清(第十一版当时):仓库里 9 个录屏 gif 在 docs/manual/assets/,使用手册 8 处在用,
    **落地页从未引用过 .gif**;用户口中的「gif 动效」指的就是这组
    CSS 自循环演算,不是位图录屏。位图录屏与打印纸材质冲突,本版仍不放进落地页。
    2026-11-14 手册换成任务页版后,assets 全改为 PNG 界面自截图,gif 随旧手册备份移出。

  2026-11-09 第十三版(用户:「CARD 01 的看板图为什么没有撑满宽度,现在靠左很奇怪」)。
  · 根因:.board-shot 还留着 920px 的 max-width 却没有 margin 居中,而本页
    内容轴是 .wrap 1120 - 2×32 = 1056px。1440 视口下标题 / 三行主张都到 x=1248,
    图证框却只到 x=1112,右边凭空多 136px 空白;再叠 .board-shot-body 22px 内衬,
    图片本身只到 x=1089 —— 两层缩进叠起来就是「靠左一小块」。
  · 修:图证框去掉 max-width、宽度跟满内容轴(与 CARD 01 标题、proof 行同一左右边界);
    深色裱边内衬 22px 收到 12px,四列截图放大约 18%,仍留一条印刷裱边不当成裸图。
    720 断点原先 .board-shot-body 与 .art-body 共用 padding:18px 16px 会把窄屏内衬
    又放大回去,拆成两条。首屏 / 三行主张 / 四条规定 / 所有动效一律不动。

  2026-11-10 第十四版(文案口径修正,用户两条,不动构图)。
  · 「示例数据只是演示,不进你的项目」从 RULE 04 的 desc 删除:真正给用户部署的
    环境不预置示例数据,这句是在向用户解释一个不存在的问题。
  · 「已有账号直接登录,没有账号联系管理员开通。」从尾卡删除:用户部署后成员
    本来就有账号(受邀走 /invite/:token 自助注册),不存在「找管理员开通」这个
    访客动作。⚠️ 2026-10-02 第二版注释里「并在末段说清『没有账号请联系管理员
    开通』」的旧口径就此作废 —— 历史记录保留,别再按它写回去。
  · 同口径一并清干净:/docs 尾卡删前半句(保留「手册 · 文档章」那条有信息量的
    指引)、(auth)/login 的 .form-hint「没有账号,找项目管理员开通」整句删除、
    产品档案的商务动线去掉「(无账号联系管理员开通)」。/assistant 尾卡讲的是
    产品说明,不受影响。
  · 删文案要补间距,否则标题贴按钮:landing 尾卡去掉 .tail-sub 后给 .tail-btns
    加 margin-top:24px,并删本页 scoped .tail-sub 规则(否则 unused selector);
    login 删 .form-hint 后给 form 加 margin-top:24px。paper.css 里的
    .landing .tail-sub 现在只服务 /assistant(/docs 重构后已无尾卡)。

  2026-11-17 恢复 CARD 04「实景体验」:5 张场景直达卡点一下即以该场景项目经理
  身份进项目页,顶栏加 #live 导航入口。显隐仍由 /auth/demo-accounts 决定 ——
  demo 开箱即用后账号自动生成,正式部署环境不配则整段连导航一起消失。
  这条链路 5850e92 删过一次,当时是「内容太多」;现在用户明确要回来。

-->
<!-- display-text: 异常不用等人发现 / 谁改的、什么时候、改了什么 / 进度和工时，一眼看出偏没偏 / 阶段是任务，不是看板列 / 迭代、阶段、里程碑，各管各的 / 门槛用规则声明，凭交接单通过 / 模板给骨架，不给剧本 -->

<script lang="ts">
  import { onMount } from 'svelte';
  import { session } from '$lib/features/auth/session.svelte';
  import { demoAccounts } from '$lib/api/auth';
  import BrandMark from '$lib/components/BrandMark.svelte';
  import { initPaperMotion } from '$lib/landing/motion';
  import '$lib/landing/paper.css';

  // 2026-11-20 定案：CARD 03 只留公众号二维码，部署的直链与 ACR pull 命令都不在页面上。
  // 获取方式由公众号后台承接；VITE_IMAGE_DOWNLOAD_URL 注入链保留但页面不读取。

  // 实景体验(CARD 04):5 个 seed 场景的直达卡。账号与 deploy/seed/seed_demo.py
  // 生成的 PROJECTY_DEMO_ACCOUNTS 一一对应,key 与 seed_demo.py 的 PROJECT_KEY 一致。
  // 显隐由后端 demo 账号接口决定:正式部署环境没配那两个变量 ⇒ 接口 enabled=false ⇒
  // 整段连导航入口一起消失,不会留下点了没反应的死锚点。
  // 卡片 href 同时带 to 与 redirect:未登录走「?demo 自动换号 → to」,
  // 已登录/手动登录走 redirect,三条路径都到项目页。
  const liveScenarios = [
    { account: 'pj_pm', key: 'PJ', name: '朴捷自研 · 版本发布', desc: 'Cursor 配一把 API Key，改动走评审、进交接单、算工时。' },
    { account: 'gov_pm', key: 'GOV', name: '智慧园区建设验收', desc: '建设、承建、监理三方进同一个项目，跨方验收评审全链路。' },
    { account: 'chg_pm', key: 'CHG', name: '银行核心账务变更', desc: 'CAB 评审流：变更窗口排期、紧急变更拦截，全程审计留痕。' },
    { account: 'ra_pm', key: 'RA', name: '雾化器注册申报', desc: '医疗器械阶段门：注册检验、临床评价，里程碑达标自动确认。' },
    { account: 'npi_pm', key: 'NPI', name: '温控面板新品导入', desc: '硬件新品导入：EVT / DVT / PVT 三个阶段验证一列一关。' },
  ];
  let liveAccounts = $state<string[] | null>(null);
  const visibleScenarios = $derived(
    liveAccounts ? liveScenarios.filter((s) => liveAccounts!.includes(s.account)) : []
  );

  // ── 80 列打孔卡点阵 ────────────────────────────────────────────────────
  // 5×7 点阵拼出 PROJECTY，起始列 13（词宽 54，左右各留 13 列居中）、起始行 2。
  // 列是动画最小单位：打孔机一列一列读过去，视觉上就是字被逐列「打」出来。
  const PUNCH_FONT: Record<string, string[]> = {
    P: ['11110', '10001', '10001', '11110', '10000', '10000', '10000'],
    R: ['11110', '10001', '10001', '11110', '10100', '10010', '10001'],
    O: ['01110', '10001', '10001', '10001', '10001', '10001', '01110'],
    J: ['00111', '00010', '00010', '00010', '00010', '10010', '01100'],
    E: ['11111', '10000', '10000', '11110', '10000', '10000', '11111'],
    C: ['01111', '10000', '10000', '10000', '10000', '10000', '01111'],
    T: ['11111', '00100', '00100', '00100', '00100', '00100', '00100'],
    Y: ['10001', '10001', '01010', '00100', '00100', '00100', '00100'],
  };
  const PUNCH_COLS = 80;
  const PUNCH_ROWS = 12;
  const PUNCH_ROW0 = 2;
  const PUNCH_COL0 = 13;
  const LETTER_GAP = 2;

  const punchColumns: boolean[][] = Array.from({ length: PUNCH_COLS }, () =>
    Array<boolean>(PUNCH_ROWS).fill(false)
  );
  let punchCursor = PUNCH_COL0;
  for (const ch of 'PROJECTY') {
    const glyph = PUNCH_FONT[ch];
    for (let r = 0; r < 7; r++) {
      for (let c = 0; c < 5; c++) {
        if (glyph[r][c] === '1') punchColumns[punchCursor + c][PUNCH_ROW0 + r] = true;
      }
    }
    punchCursor += 5 + LETTER_GAP;
  }

  // 首屏标题逐字打印的字符序列。拉丁段保留 stencil 材质，中文不套 stencil。
  // 每个字是独立 span，SSR 输出完整文本（SEO / 无 JS 都在），逐字效果由 WAAPI 叠加。
  const heroLine1: { t: string; stencil?: boolean }[] = [
    ...'让 '.split('').map((t) => ({ t })),
    ...'AI AGENT'.split('').map((t) => ({ t, stencil: true })),
  ];
  const heroLine2 = '成为团队一员'.split('');
  const heroCharTotal = heroLine1.length + heroLine2.length;

  // 印刷校验条：不是内容，是打孔卡边角的版式标记（竖排队号 + 条码 + 印章）。
  const MARK_BARS = [3, 7, 2, 9, 4, 6, 2, 8, 5, 3, 9, 4, 6, 2];

  // ── 能力区：主张 + CSS 自绘界面示意 ───────────────────────────────────
  // 不再用真实截图局部：截图里的小字缩到整页宽度后读不清，还把页面变成字海。
  // 示意图只保留「证据本身」——一条告警、两行日志、一个进度读数，每条 ≤ 6 段文字。
  const proofs = [
    {
      no: 'PRINT 02',
      kind: 'anomaly',
      title: '异常不用等人发现',
      desc: '顺带能力：命中即进异常事件。',
      cap: '异常事件 · 命中记录',
      alt: '界面示意：一条高等级异常命中记录，右侧是逐次升高的命中趋势',
    },
    {
      no: 'PRINT 03',
      kind: 'audit',
      title: '谁改的、什么时候、改了什么',
      desc: '顺带能力：人与工具同一份日志，可查可导出。',
      cap: '审计日志 · 操作行',
      alt: '界面示意：两行审计日志，分别标注时间与 WEB / MCP 来源',
    },
    {
      no: 'PRINT 04',
      kind: 'health',
      title: '进度和工时，一眼看出偏没偏',
      desc: '改动走评审、进交接单、算工时，不用人肉搬运。',
      cap: '项目健康度 · 进度条',
      alt: '界面示意：任务总数、完成进度条与工时偏差读数',
    },
  ];
  const SPARK = [18, 26, 22, 38, 30, 52, 44, 78];

  // ── 四条规定：一行一条，左文右图左右交替（顿挫感），配图纯 CSS ─────────
  const rules = [
    {
      no: 'RULE 01',
      idx: '01',
      art: 'board',
      title: '阶段是任务，不是看板列',
      desc: '看板只有四列通用生命周期，阶段做成任务推进，天然带负责人、依赖和文档。',
      artAlt: '示意图：四列看板，列中是任务卡，其中一张被高亮',
    },
    {
      no: 'RULE 02',
      idx: '02',
      art: 'tracks',
      title: '迭代、阶段、里程碑，各管各的',
      desc: '迭代管排期，阶段管进度，里程碑管达成，互不从属。',
      artAlt: '示意图：三条长度不同、互不对齐的平行轨道，各有一个节点',
    },
    {
      no: 'RULE 03',
      idx: '03',
      art: 'gate',
      title: '门槛用规则声明，凭交接单通过',
      desc: '流转约束写在规则里，放行凭交接单举证。',
      artAlt: '示意图：任务经过一道闸门，凭一张交接单放行',
    },
    {
      no: 'RULE 04',
      idx: '04',
      art: 'skeleton',
      title: '模板给骨架，不给剧本',
      desc: '新项目从模板长出骨架：四列、阶段链、阶段门、里程碑。',
      artAlt: '示意图：虚线骨架框里是空格，向外长出三个实心块',
    },
  ];
  const TRACKS = [78, 52, 92];

  let navScrolled = $state(false);

  onMount(() => {
    const root = document.querySelector<HTMLElement>('.landing');
    if (!root) return;
    return initPaperMotion(root, (scrolled) => (navScrolled = scrolled));
  });

  onMount(() => {
    // 失败静默:接口挂了只是少一段营销内容,不影响页面其余部分。
    demoAccounts()
      .then((res) => {
        if (res.data.enabled) liveAccounts = res.data.accounts.map((a) => a.account);
      })
      .catch(() => {});
  });

  // 本页独有的签名动作：标题逐字打出 + 孔阵逐列扫入。两者同属「一次打印」编排，
  // 不循环、不常驻；系统开启减少动态效果时直接 return，元素保持默认可见态。
  onMount(() => {
    if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    const started: Animation[] = [];
    // ① 行式打印机逐字吐字：不是渐显，是「啪」地出现（2ms + fill backwards）。
    document.querySelectorAll<HTMLElement>('[data-type]').forEach((el, i) => {
      started.push(
        el.animate([{ opacity: 0 }, { opacity: 1 }], {
          duration: 2,
          delay: 180 + i * 58,
          easing: 'linear',
          fill: 'backwards',
        })
      );
    });
    // ② 打孔机逐列读卡：80 列 × 12ms，线性不减速（机器不减速），
    //    起点压在逐字扫程中段，让两个动作连成一个。
    document.querySelectorAll<HTMLElement>('[data-punch]').forEach((el, i) => {
      started.push(
        el.animate([{ opacity: 0 }, { opacity: 1 }], {
          duration: 90,
          delay: 420 + i * 12,
          easing: 'linear',
          fill: 'backwards',
        })
      );
    });
    return () => {
      for (const anim of started) anim.cancel();
    };
  });
</script>

<svelte:head>
  <title>朴捷 — 让 AI Agent 成为团队一员</title>
  <meta
    name="description"
    content="朴捷，内网项目管理系统。用顺手的 AI 编码工具干活，产出走评审、进交接单、算工时，直接进项目。"
  />
  <meta property="og:type" content="website" />
  <meta property="og:site_name" content="朴捷" />
  <meta property="og:title" content="朴捷 — 让 AI Agent 成为团队一员" />
  <meta
    property="og:description"
    content="内网项目管理系统：AI 工具产出走评审、进交接单、算工时，直接进项目。"
  />
  <meta name="twitter:card" content="summary_large_image" />
  {#if import.meta.env.VITE_SITE_URL}
    <link rel="canonical" href={`${import.meta.env.VITE_SITE_URL}/landing`} />
    <meta property="og:image" content={`${import.meta.env.VITE_SITE_URL}/screenshots/kanban-board.png`} />
  {/if}
  <link rel="preload" href="/fonts/pj-display-900.woff2" as="font" type="font/woff2" crossorigin="anonymous" />
  <link rel="preload" href="/fonts/pj-display-700.woff2" as="font" type="font/woff2" crossorigin="anonymous" />
  <link rel="preload" href="/fonts/pj-stencil-900.woff2" as="font" type="font/woff2" crossorigin="anonymous" />
</svelte:head>

<main class="landing">
  <div class="grain" aria-hidden="true"></div>

  <header class="nav" class:scrolled={navScrolled}>
    <div class="nav-inner">
      <a href="/landing" class="brand"><BrandMark size={28} /></a>
      <nav class="nav-links" aria-label="主导航">
        <a href="#capabilities">产品能力</a>
        <a href="#philosophy">产品约定</a>
        {#if visibleScenarios.length > 0}
          <a href="#live">实景体验</a>
        {/if}
        <a href="/manual" target="_blank" rel="noopener noreferrer">使用手册</a>
      </nav>
      <div class="nav-cta">
        {#if session.accessToken}
          <a href="/dashboard" class="btn btn-primary">进入工作台</a>
        {:else}
          <a href="/login" class="btn btn-primary">登录</a>
        {/if}
      </div>
    </div>
  </header>

  <!-- 屏 01 · 打孔卡：整块一屏内完整可见。首屏不放任何产品截图 —— 品牌表达归首屏，
       产品界面从第二屏开始。卡内文案整体居中,校验条只是绝对定位的纸边标记。 -->
  <section class="hero">
    <div class="wrap">
      <div class="paper-card hero-card">
        <div class="card-meta" data-enter>
          <span>FORM PROJ-80</span>
          <span class="card-meta-mid">PROJECTY SYSTEMS · INTERNAL USE</span>
          <span>CARD NO. 001</span>
        </div>

        <div class="hero-grid">
          <div class="hero-copy">
            <h1 class="hero-title" aria-label="让 AI AGENT 成为团队一员">
              <span class="hero-line" aria-hidden="true">
                {#each heroLine1 as ch, i}
                  <span class="hero-ch" class:stencil={ch.stencil} data-type={i}>{ch.t}</span>
                {/each}
              </span>
              <span class="hero-line" aria-hidden="true">
                {#each heroLine2 as ch, i}
                  <span class="hero-ch" data-type={heroLine1.length + i}>{ch}</span>
                {/each}
              </span>
            </h1>
            <p class="hero-desc" data-enter data-delay={heroCharTotal * 58 + 200}>
              AI 工具产出走评审、进交接单、算工时。
            </p>
            <div class="hero-cta" data-enter data-delay={heroCharTotal * 58 + 300}>
              {#if session.accessToken}
                <a href="/dashboard" class="btn btn-primary btn-lg">进入工作台</a>
              {:else}
                <a href="/login" class="btn btn-primary btn-lg">登录</a>
              {/if}
              <a href="#deploy" class="btn btn-ghost btn-lg">获取部署</a>
            </div>
          </div>

          <!-- 印刷校验条：纯版式元素，不是内容、不是截图，也不抢焦点。 -->
          <div class="hero-mark" aria-hidden="true">
            <span class="mark-id">PROJECTY · 001</span>
            <span class="mark-bars">
              {#each MARK_BARS as n}
                <i style="opacity: {0.22 + n * 0.07}"></i>
              {/each}
            </span>
            <span class="mark-stamp">PJ</span>
          </div>
        </div>

        <!-- 签名动作：80 列孔阵由打印头从左往右逐列打出 PROJECTY -->
        <div class="punch-band">
          <div class="punch-grid" aria-hidden="true">
            {#each punchColumns as col, i}
              <div class="punch-col" data-punch={i}>
                {#each col as punched}
                  <span class="hole" class:punched></span>
                {/each}
              </div>
            {/each}
          </div>
          <p class="punch-cap" aria-hidden="true">
            <span>80-COLUMN PUNCHED CARD</span>
            <span>READ LEFT → RIGHT</span>
          </p>
        </div>
      </div>

      <p class="hero-facts" data-enter data-delay={heroCharTotal * 58 + 500}>
        内网部署 · 标准 MCP 接入 · 以本人身份操作项目
      </p>
    </div>
  </section>

  <div class="perf" aria-hidden="true"></div>

  <!-- 屏 02 · CARD 01：先给一张完整看板，再用三行「主张 + 自绘证据」逐处说明 -->
  <section id="capabilities" class="caps">
    <div class="wrap">
      <div class="section-head" data-reveal>
        <p class="section-no">CARD 01</p>
        <h2>真正管得住 AI 的部分</h2>
        <p class="section-sub">产出走评审、进交接单、算工时。</p>
      </div>

      <!-- 第二屏主视觉：唯一一张真实产品截图，完整看板，不做局部放大。
           首帧即可见，不挂 data-reveal（锚点直达 / 打印 / reduced-motion 都不留白）。 -->
      <figure class="board-shot">
        <figcaption class="detail-cap">
          <span class="figure-no">PRINT 01</span>
          <span class="cap-cn">项目看板 · 四列通用生命周期</span>
          <span class="figure-src">SRC 实例实拍</span>
        </figcaption>
        <div class="board-shot-body">
          <img
            src="/screenshots/kanban-board.png"
            width="1840"
            height="927"
            alt="项目看板截图：待处理、进行中、评审中、已完成四列通用生命周期，列中是带类型、优先级与截止时间的任务卡"
          />
        </div>
      </figure>

      {#each proofs as proof}
        <article class="proof" data-reveal>
          <div class="proof-text">
            <p class="proof-no">{proof.no}</p>
            <h3>{proof.title}</h3>
            <p class="proof-desc">{proof.desc}</p>
          </div>
          <figure class="detail">
            <figcaption class="detail-cap">
              <span class="figure-no">{proof.no}</span>
              <span class="cap-cn">{proof.cap}</span>
              <span class="figure-src">SRC 界面示意</span>
            </figcaption>
            <div class="detail-body art-body">
              {#if proof.kind === 'anomaly'}
                <div class="art art-alert" role="img" aria-label={proof.alt}>
                  <div class="art-row">
                    <span class="art-badge">高</span>
                    <span class="art-label">A4 批量滥用</span>
                    <span class="art-count">× 12</span>
                  </div>
                  <div class="art-spark" aria-hidden="true">
                    {#each SPARK as h}
                      <i style="height: {h}%"></i>
                    {/each}
                  </div>
                </div>
              {:else if proof.kind === 'audit'}
                <div class="art art-log" role="img" aria-label={proof.alt}>
                  <div class="art-log-row">
                    <span class="art-time">09:48</span>
                    <span class="art-src">WEB</span>
                    <span class="art-act">新建字段</span>
                  </div>
                  <div class="art-log-row">
                    <span class="art-time">09:51</span>
                    <span class="art-src agent">MCP</span>
                    <span class="art-act">流转状态</span>
                  </div>
                </div>
              {:else}
                <div class="art art-health" role="img" aria-label={proof.alt}>
                  <div class="art-health-top">
                    <span class="art-big">11</span>
                    <span class="art-big-label">项任务</span>
                    <span class="art-dev">+2.5h</span>
                  </div>
                  <div class="art-bar" aria-hidden="true"><i></i></div>
                  <div class="art-ticks" aria-hidden="true"><span>0</span><span>11</span></div>
                </div>
              {/if}
            </div>
          </figure>
        </article>
      {/each}

      <!-- 文档是「产品能力」下的一条路标,不是与产品能力平级的第二个首页入口。 -->
      <a class="assistant-link docs-link" id="cap-docs" href="/docs" data-reveal>
        文档与执行：交接单、评审意见写在项目文档里 <span aria-hidden="true">→</span>
      </a>
    </div>
  </section>

  <div class="perf" aria-hidden="true"></div>

  <!-- 屏 03 · CARD 02：四条规定，一行一条、左文右图左右交替（顿挫感），
       不要 2×2 田字格；配图全部纯图形，图内零文字。 -->
  <section id="philosophy" class="rules">
    <div class="wrap">
      <div class="section-head" data-reveal>
        <p class="section-no">CARD 02</p>
        <h2>项目怎么管，先立四条规定</h2>
      </div>
      <div class="rule-list">
        {#each rules as rule, i}
          <article class="rule" class:flip={i % 2 === 1} data-reveal>
            <div class="rule-text">
              <div class="rule-head">
                <span class="rule-idx">{rule.idx}</span>
                <p class="rule-no">{rule.no}</p>
              </div>
              <h3>{rule.title}</h3>
              <p class="rule-desc">{rule.desc}</p>
            </div>

            <div class="rule-art" role="img" aria-label={rule.artAlt}>
              {#if rule.art === 'board'}
                <div class="g-board" aria-hidden="true">
                  <div class="g-col">
                    <i class="g-card hot"></i><i class="g-card"></i><i class="g-card"></i>
                  </div>
                  <div class="g-col"><i class="g-card"></i><i class="g-card"></i></div>
                  <div class="g-col"><i class="g-card"></i></div>
                  <div class="g-col"><i class="g-card"></i><i class="g-card"></i></div>
                </div>
              {:else if rule.art === 'tracks'}
                <div class="g-tracks" aria-hidden="true">
                  {#each TRACKS as w, j}
                    <div class="g-track">
                      <i style="width: {w}%"></i>
                      <span class:hot={j === 2} style="left: {w}%"></span>
                    </div>
                  {/each}
                </div>
              {:else if rule.art === 'gate'}
                <div class="g-gate" aria-hidden="true">
                  <span class="g-doc"></span>
                  <span class="g-arrow"></span>
                  <span class="g-bars"><i></i><i></i><i></i></span>
                  <span class="g-arrow"></span>
                  <span class="g-pass"></span>
                </div>
              {:else}
                <div class="g-skel" aria-hidden="true">
                  <div class="g-frame"><i></i><i></i><i></i><i></i></div>
                  <span class="g-dots"></span>
                  <div class="g-out"><i></i><i></i><i></i></div>
                </div>
              {/if}
            </div>
          </article>
        {/each}
      </div>
    </div>
  </section>

  <div class="perf" aria-hidden="true"></div>

  <!-- 屏 03 · CARD 03：社区版部署，永久免费。2026-11-20 用户定案：
       只留公众号二维码，部署的直链与 ACR pull 命令都不在页面上，获取方式由公众号承接。 -->
  <section id="deploy" class="deploy">
    <div class="wrap">
      <div class="section-head" data-reveal>
        <p class="section-no">CARD 03</p>
        <h2>自己部署 · 社区版永久免费</h2>
        <p class="section-sub">关注公众号后获取</p>
      </div>
      <div class="deploy-gate" data-reveal>
        <div class="gate-qr">
          <img src="/screenshots/wechat-official-qr.jpg" alt="公众号二维码" width="176" height="176" />
        </div>
        <p class="gate-label">公众号</p>
      </div>
    </div>
  </section>

  <!-- 屏 04 · CARD 04：实景体验。5 个 seed 场景的直达卡,和 CARD 01-03 同一套
       章节语言;显隐由 demoAccounts() 决定(正式部署环境整段不出现)。 -->
  {#if visibleScenarios.length > 0}
    <section id="live" class="live">
      <div class="wrap">
        <!-- 不挂 data-reveal:本段由 demoAccounts() 异步决定显隐,晚于
             initPaperMotion 的挂载期扫描,挂了也不进渐显编排(且容易误读成会永久隐藏)。 -->
        <div class="section-head">
          <p class="section-no">CARD 04</p>
          <h2>真实数据，亲手试试</h2>
          <p class="section-sub">五个行业场景，点一张卡直接进入。</p>
        </div>
        <div class="live-grid">
          {#each visibleScenarios as s, i (s.key)}
            <a class="live-card" href={`/login?demo=${s.account}&to=/projects/${s.key}&redirect=/projects/${s.key}`} target="_blank" rel="noopener noreferrer">
              <span class="live-top">
                <span class="live-no">DEMO {String(i + 1).padStart(2, '0')}</span>
                <span class="live-key">PROJ {s.key}</span>
              </span>
              <span class="live-name">{s.name}</span>
              <span class="live-desc">{s.desc}</span>
              <span class="live-enter">以 <code>{s.account}</code> 进入</span>
            </a>
          {/each}
        </div>
      </div>
    </section>
  {/if}

  <!-- 屏 05 · 尾卡：紧凑收尾，不占整屏 -->
  <section class="cta">
    <div class="wrap">
      <div class="paper-card tail-card" data-reveal>
        <div class="card-meta">
          <span>FORM PROJ-80</span>
          <span class="card-meta-mid">PROJECTY SYSTEMS · INTERNAL USE</span>
          <span>CARD NO. 002</span>
        </div>
        <p class="tail-run" aria-hidden="true">RUN</p>
        <h2 class="tail-title">开始使用</h2>
        <div class="tail-btns">
          {#if session.accessToken}
            <a href="/dashboard" class="btn btn-primary btn-lg">进入工作台</a>
          {:else}
            <a href="/login" class="btn btn-primary btn-lg">登录</a>
          {/if}
        </div>
        <div class="tail-contact">
          <p class="tail-contact-title">还在评估，或需要部署支持</p>
          <div class="tail-contact-row">
            <a href="tel:+8617621753022"><span class="tail-contact-label">电话</span>176 2175 3022</a>
            <a href="mailto:m17621753022@163.com"><span class="tail-contact-label">邮箱</span>m17621753022@163.com</a>
            <span><span class="tail-contact-label">微信</span>nihaobaoleiH</span>
          </div>
        </div>
      </div>
    </div>
  </section>

  <footer class="footer">
    <div class="footer-inner">
      <span>© 2026 朴捷</span>
      <span class="footer-eng">Projecty</span>
    </div>
  </footer>
</main>

<style>
  /* 纸张基底 / 齿孔 / grain / nav / btn / paper-card / card-meta / section-head /
     tail-card / footer 全部复用 $lib/landing/paper.css（与 /docs、/assistant 共享）。
     这里只放本页专有的构图、签名动作与自绘示意图样式。 */

  .wrap {
    max-width: 1120px;
    margin: 0 auto;
    padding: 0 32px;
  }

  /* reduced-motion 下 initPaperMotion 直接 return，.nav 永远拿不到 .scrolled；
     给本页导航一个默认深炭底，浅色字在奶油卡滚上来时也保持对比度。
     scoped，不影响另外两页。 */
  .landing .nav {
    background: var(--color-bg);
  }

  /* ── 屏 01 · 打孔卡 ───────────────────────────────────────────────
     一屏一个焦点：卡片自身。第十二版起卡内内容居中(去掉右侧截图后不再需要
     左重右轻的栅格),但打孔卡本身的非对称零件照旧:左上切角、档案行两端对齐、
     孔阵说明两端对齐、纸边竖排校验条。首屏不放截图,产品界面从第二屏开始。 */
  .hero {
    padding: 56px 0 0;
  }
  .hero-card {
    padding: 28px 48px 32px;
    position: relative;
  }
  /* 第十二版:右侧局部图删掉后不再留 92px 的布局列,文案整块居中。
     校验条改为绝对定位的纸边标记,不参与内容流。 */
  .hero-grid {
    display: block;
    padding: 40px 0 34px;
  }
  .hero-copy {
    max-width: 780px;
    margin: 0 auto;
    text-align: center;
  }
  .hero-title {
    font-family: 'PJ Display', var(--font-ui);
    font-weight: 900;
    font-size: clamp(42px, 5.4vw, 72px);
    line-height: 1.14;
    letter-spacing: -0.015em;
    margin: 0 0 24px;
    color: var(--color-paper-ink);
  }
  .hero-line {
    display: block;
    white-space: nowrap;
  }
  .hero-ch {
    display: inline-block;
    white-space: pre;
  }
  .hero-ch.stencil {
    font-family: 'PJ Stencil', var(--font-mono);
    font-size: 1.02em;
    letter-spacing: 0.01em;
  }
  .hero-desc {
    font-size: 16px;
    line-height: 1.65;
    color: var(--color-paper-ink-2);
    margin: 0 auto 28px;
    max-width: 40ch;
  }
  .hero-cta {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: 12px;
  }

  /* 印刷校验条:竖排队号 / 条码 / 印章,绝对定位在纸卡右边缘。
     它是版式零件不是内容,居中后不该在右侧占一列把文案挤偏。 */
  .hero-mark {
    position: absolute;
    top: 50%;
    right: 14px;
    transform: translateY(-50%);
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    height: 208px;
    opacity: 0.72;
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--color-paper-muted);
  }
  .mark-id {
    writing-mode: vertical-rl;
    white-space: nowrap;
  }
  .mark-bars {
    display: flex;
    align-items: stretch;
    gap: 3px;
    height: 62px;
  }
  .mark-bars i {
    display: block;
    width: 2px;
    background: var(--color-paper-ink);
  }
  .mark-stamp {
    display: grid;
    place-items: center;
    width: 44px;
    height: 44px;
    border: 2px solid var(--color-primary);
    border-radius: 2px;
    color: var(--color-paper-ink);
    font-size: 12px;
    letter-spacing: 0.04em;
    transform: rotate(-6deg);
  }

  /* 孔阵横贯卡底：80 列 × 12 行，列是网格子项（动画按列扫）。 */
  .punch-band {
    padding-top: 26px;
    border-top: 1px solid var(--color-paper-line);
  }
  .punch-grid {
    display: grid;
    grid-template-columns: repeat(80, 1fr);
    gap: 3px;
  }
  .punch-col {
    display: grid;
    gap: 3px;
  }
  .hole {
    aspect-ratio: 1;
    border-radius: 1px;
    background: rgba(30, 35, 32, 0.12);
  }
  .hole.punched {
    background: var(--color-paper-ink);
  }
  .punch-cap {
    display: flex;
    justify-content: space-between;
    margin: 12px 0 0;
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.16em;
    color: var(--color-paper-muted);
  }
  .hero-facts {
    margin: 20px 0 0;
    text-align: center;
    font-size: 12px;
    letter-spacing: 0.08em;
    color: var(--color-text-muted);
  }

  /* ── 通用图证框 ───────────────────────────────────────────────────
     不加投影（平纸规则），层次只靠发丝线与色调阶梯。 */
  .board-shot,
  .detail {
    margin: 0;
    border: 1px solid var(--color-border);
    border-radius: 4px;
    background: var(--color-surface);
    overflow: hidden;
  }
  .detail-cap {
    display: flex;
    align-items: center;
    gap: 9px;
    padding: 9px 14px;
    border-bottom: 1px solid var(--color-border-weak);
    background: var(--color-surface-raised);
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.06em;
    color: var(--color-text-muted);
  }
  .detail-cap .figure-src {
    margin-left: auto;
    white-space: nowrap;
  }
  .cap-cn {
    font-family: var(--font-ui);
    letter-spacing: 0;
  }

  /* ── 屏 02 · 完整看板截图 ───────────────────────────────────────── */
  .caps {
    padding: 24px 0 88px;
  }
  .caps .section-head {
    margin-bottom: 28px;
  }
  /* 第十三版:图证框必须跟标题、三行主张共用同一条左右边界(内容轴 1056px)。
     旧的 max-width:920px 没有配 margin 居中,右边白留 136px,整块看着靠左。 */
  .board-shot {
    width: 100%;
    max-width: none;
    margin-bottom: 24px;
  }
  .board-shot-body {
    padding: 12px;
    background: #0d1116;
  }
  .board-shot-body img {
    display: block;
    width: 100%;
    height: auto;
    border: 1px solid var(--color-border-weak);
    border-radius: 3px;
  }

  /* ── 屏 02 · 三行主张 + CSS 自绘界面示意 ────────────────────────── */
  .proof {
    display: grid;
    grid-template-columns: minmax(0, 0.8fr) minmax(0, 1.2fr);
    gap: 64px;
    align-items: center;
    padding: 36px 0;
    border-top: 1px solid var(--color-border-weak);
  }
  .proof-no {
    margin: 0 0 14px;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.16em;
    color: var(--color-primary-strong);
  }
  .proof-text h3 {
    font-family: 'PJ Display', var(--font-ui);
    font-weight: 700;
    font-size: 24px;
    line-height: 1.35;
    letter-spacing: -0.01em;
    margin: 0 0 12px;
  }
  .proof-desc {
    margin: 0;
    max-width: 34ch;
    font-size: 16px;
    line-height: 1.7;
    color: var(--color-text-secondary);
  }
  .art-body {
    display: flex;
    justify-content: center;
    align-items: center;
    min-height: 168px;
    padding: 36px 34px;
    background: #0d1116;
  }
  .art {
    width: 100%;
    max-width: 440px;
    font-family: var(--font-ui);
    border: 1px solid #2b323c;
    border-radius: 3px;
    background: #171c23;
  }
  /* ① 异常命中记录 */
  .art-alert {
    padding: 16px 18px;
  }
  .art-row {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .art-badge {
    padding: 3px 8px;
    border: 1px solid rgba(242, 180, 92, 0.5);
    border-radius: 2px;
    background: rgba(233, 161, 59, 0.1);
    color: #f2b45c;
    font-size: 11px;
    white-space: nowrap;
  }
  .art-label {
    font-size: 14px;
    color: #ece7d8;
  }
  .art-count {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: 13px;
    color: #f2b45c;
  }
  .art-spark {
    display: flex;
    align-items: flex-end;
    gap: 6px;
    height: 46px;
    margin-top: 16px;
    padding-top: 12px;
    border-top: 1px solid #232931;
  }
  .art-spark i {
    flex: 1;
    border-radius: 1px 1px 0 0;
    background: #3a424e;
  }
  .art-spark i:last-child {
    background: var(--color-primary);
  }
  /* ② 审计日志两行 */
  .art-log {
    padding: 4px 0;
  }
  .art-log-row {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 11px 18px;
    border-bottom: 1px solid #232931;
  }
  .art-log-row:last-child {
    border-bottom: 0;
  }
  .art-time {
    font-family: var(--font-mono);
    font-size: 12px;
    color: #91938a;
  }
  .art-src {
    padding: 2px 7px;
    border: 1px solid #3a424e;
    border-radius: 2px;
    font-family: var(--font-mono);
    font-size: 10px;
    letter-spacing: 0.08em;
    color: #c9c4b4;
  }
  .art-src.agent {
    border-color: rgba(242, 180, 92, 0.45);
    color: #f2b45c;
  }
  .art-act {
    font-size: 13px;
    color: #ece7d8;
  }
  /* ③ 进度与工时偏差 */
  .art-health {
    padding: 18px 20px 20px;
  }
  .art-health-top {
    display: flex;
    align-items: baseline;
    gap: 10px;
  }
  .art-big {
    font-family: var(--font-mono);
    font-size: 44px;
    font-weight: 700;
    line-height: 1;
    color: #ece7d8;
  }
  .art-big-label {
    font-size: 12px;
    color: #91938a;
  }
  .art-dev {
    margin-left: auto;
    font-family: var(--font-mono);
    font-size: 13px;
    color: var(--color-primary);
  }
  .art-bar {
    height: 8px;
    margin-top: 20px;
    border-radius: 2px;
    background: #232931;
    overflow: hidden;
  }
  .art-bar i {
    display: block;
    width: 73%;
    height: 100%;
    background: var(--color-primary);
  }
  .art-ticks {
    display: flex;
    justify-content: space-between;
    margin-top: 8px;
    font-family: var(--font-mono);
    font-size: 10px;
    color: #91938a;
  }
  .assistant-link {
    display: inline-block;
    margin-top: 28px;
    font-size: 15px;
    color: var(--color-primary-strong);
    text-decoration: none;
    border-bottom: 1px solid transparent;
  }
  .assistant-link:hover {
    border-bottom-color: currentColor;
  }
  /* 两条能力路标上下排,权重低于 proof 卡;文档不再占主导航一席。 */
  .docs-link {
    display: block;
    margin-top: 14px;
  }

  /* ── 屏 03 · 四条规定：一行一条，左文右图左右交替 ─────────────────
     「顿挫感」来自三处：奇偶行左右互换、大编号与小档案号一大一小、
     图区奇偶行错位 16px + 行距不等。图内零文字，纯图形。 */
  .rules {
    padding: 24px 0 96px;
  }
  .rule-list {
    margin-top: 24px;
    border-top: 1px solid var(--color-border-weak);
  }
  .rule {
    display: grid;
    grid-template-columns: minmax(0, 1fr) minmax(0, 0.86fr);
    gap: 72px;
    align-items: center;
    padding: 40px 0 44px;
    border-bottom: 1px solid var(--color-border-weak);
  }
  .rule.flip {
    grid-template-columns: minmax(0, 0.86fr) minmax(0, 1fr);
    padding: 32px 0 38px;
  }
  .rule.flip .rule-text {
    order: 2;
  }
  .rule.flip .rule-art {
    order: 1;
    margin-top: 18px;
    margin-bottom: -18px;
  }
  .rule-head {
    display: flex;
    align-items: baseline;
    gap: 16px;
    margin-bottom: 14px;
  }
  .rule-idx {
    font-family: var(--font-mono);
    font-size: 36px;
    font-weight: 700;
    line-height: 1;
    letter-spacing: -0.03em;
    color: var(--color-primary);
  }
  .rule-no {
    margin: 0;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.16em;
    color: var(--color-text-muted);
  }
  .rule h3 {
    font-family: 'PJ Display', var(--font-ui);
    font-weight: 700;
    font-size: 24px;
    line-height: 1.4;
    letter-spacing: -0.01em;
    margin: 0 0 12px;
  }
  .rule-desc {
    margin: 0;
    max-width: 42ch;
    font-size: 15px;
    line-height: 1.75;
    color: var(--color-text-secondary);
  }
  .rule-art {
    display: grid;
    place-items: center;
    height: 158px;
    padding: 22px 26px;
    border: 1px solid var(--color-border);
    border-radius: 4px;
    background: #0d1116;
  }
  .rule:nth-child(3) .rule-art {
    height: 176px;
  }

  /* ① 四列看板：列是细长容器，卡片是矩形，一张琥珀高亮 */
  .g-board {
    display: flex;
    gap: 10px;
    width: 100%;
    height: 100%;
  }
  .g-col {
    flex: 1;
    display: flex;
    flex-direction: column;
    gap: 7px;
    padding: 9px 7px;
    border: 1px solid #2b323c;
    border-radius: 2px;
    background: #171c23;
  }
  .g-col::before {
    content: '';
    display: block;
    width: 60%;
    height: 4px;
    margin-bottom: 3px;
    border-radius: 1px;
    background: #3a424e;
  }
  .g-card {
    height: 17px;
    border: 1px solid #3a424e;
    border-radius: 2px;
    background: #1d232b;
  }
  .g-card.hot {
    border-color: rgba(242, 180, 92, 0.6);
    background: rgba(233, 161, 59, 0.16);
  }
  /* ② 三条互不对齐的平行轨道 */
  .g-tracks {
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 24px;
    width: 100%;
    padding: 0 12px;
  }
  .g-track {
    position: relative;
    height: 2px;
    background: #2b323c;
  }
  .g-track i {
    position: absolute;
    left: 0;
    top: -4px;
    height: 10px;
    border-radius: 1px;
    background: #3a424e;
  }
  .g-track span {
    position: absolute;
    top: -7px;
    width: 16px;
    height: 16px;
    border: 1px solid #3a424e;
    border-radius: 50%;
    background: #0d1116;
    transform: translateX(-50%);
  }
  .g-track span.hot {
    border-color: var(--color-primary);
    background: rgba(233, 161, 59, 0.2);
  }
  /* ③ 闸门：任务 → 三道竖线（中间琥珀）→ 交接单 → 通过 */
  .g-gate {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    width: 100%;
  }
  .g-doc,
  .g-pass {
    width: 52px;
    height: 64px;
    flex: none;
    border: 1px solid #3a424e;
    border-radius: 2px;
    background: #1d232b;
  }
  .g-pass {
    border-color: rgba(242, 180, 92, 0.55);
    background: repeating-linear-gradient(
      -45deg,
      rgba(233, 161, 59, 0.14) 0 4px,
      transparent 4px 9px
    );
  }
  .g-arrow {
    flex: 1;
    min-width: 14px;
    height: 1px;
    background: #3a424e;
    position: relative;
  }
  .g-arrow::after {
    content: '';
    position: absolute;
    right: 0;
    top: -3px;
    width: 7px;
    height: 7px;
    border-top: 1px solid #3a424e;
    border-right: 1px solid #3a424e;
    transform: rotate(45deg);
  }
  .g-bars {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 66px;
  }
  .g-bars i {
    width: 3px;
    height: 100%;
    background: #3a424e;
  }
  .g-bars i:nth-child(2) {
    background: var(--color-primary);
  }
  /* ④ 模板骨架：虚线框 + 空格 → 虚线连接 → 实心块 */
  .g-skel {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 10px;
    width: 100%;
  }
  .g-frame {
    display: grid;
    grid-template-columns: repeat(2, 46px);
    gap: 8px;
    padding: 12px;
    flex: none;
    border: 1px dashed #3a424e;
    border-radius: 2px;
  }
  .g-frame i {
    height: 24px;
    border: 1px dashed #3a424e;
    border-radius: 2px;
  }
  .g-dots {
    flex: 1;
    min-width: 18px;
    height: 1px;
    border-top: 1px dashed #3a424e;
  }
  .g-out {
    display: grid;
    grid-template-columns: repeat(3, 30px);
    gap: 8px;
    flex: none;
  }
  .g-out i {
    height: 38px;
    border: 1px solid #3a424e;
    border-radius: 2px;
    background: #1d232b;
  }
  .g-out i:nth-child(2) {
    border-color: rgba(242, 180, 92, 0.55);
    background: rgba(233, 161, 59, 0.16);
  }

  /* ── 四条规定 · 自循环演算(第十二版恢复) ──────────────────────────
     第九版把它们当成「持续抢注意力」删了、第十一版换成静态纯图形,用户点名要回来。
     纪律:① 0% / 100% 帧 = 当前静态基态 —— 动效没跑、被 reduce 冻结、只截一帧时,
     四张图依然完整可读;② 只动 transform / opacity / 少量描边与底色;
     ③ 周期 6~8s 且彼此错开,不同步闪;④ 冻结由共享 paper.css 的
     @media (prefers-reduced-motion: reduce) 统一处理(0.01ms / 1 次),本页零 JS。 */

  /* ① 任务在四列间推进:高亮按列从左到右扫过去,第一列那张常亮作锚点 */
  @keyframes g-card-scan {
    0%, 68%, 100% { border-color: #3a424e; background: #1d232b; }
    76%, 88% { border-color: rgba(242, 180, 92, 0.6); background: rgba(233, 161, 59, 0.16); }
  }
  .g-board .g-card {
    animation: g-card-scan 8s ease-in-out infinite;
  }
  .g-board .g-col:nth-child(2) .g-card { animation-delay: 0.9s; }
  .g-board .g-col:nth-child(3) .g-card { animation-delay: 1.8s; }
  .g-board .g-col:nth-child(4) .g-card { animation-delay: 2.7s; }
  .g-board .g-card.hot { animation: none; }

  /* ② 迭代 / 阶段 / 里程碑各管各的:三个节点按不同周期漂移,始终不对齐 */
  @keyframes g-node-drift {
    0%, 100% { transform: translateX(-50%); }
    50% { transform: translateX(calc(-50% - 18px)); }
  }
  .g-track span {
    animation: g-node-drift 6s ease-in-out infinite;
  }
  .g-track:nth-child(2) span { animation-duration: 7.5s; animation-delay: -2s; }
  .g-track:nth-child(3) span { animation-duration: 5.2s; animation-delay: -3.4s; }

  /* ③ 交接单递进 → 闸门竖线让开 → 通过后盖章 */
  @keyframes g-doc-feed {
    0%, 18%, 82%, 100% { transform: translateX(0); opacity: 1; }
    42%, 58% { transform: translateX(14px); opacity: 0.45; }
  }
  @keyframes g-gate-open {
    0%, 30%, 100% { transform: scaleY(1); }
    48%, 70% { transform: scaleY(0.6); }
  }
  @keyframes g-pass-stamp {
    0%, 46%, 100% { transform: scale(1); }
    58%, 76% { transform: scale(1.06); }
  }
  .g-gate .g-doc { animation: g-doc-feed 7s ease-in-out infinite; }
  .g-gate .g-bars i:nth-child(2) { animation: g-gate-open 7s ease-in-out infinite; }
  .g-gate .g-pass { animation: g-pass-stamp 7s ease-in-out infinite; }

  /* ④ 模板先给骨架:虚线空格依次填实,再向外长出实心块 */
  @keyframes g-fill-in {
    0%, 18%, 100% { background: transparent; border-color: #3a424e; }
    44%, 70% { background: rgba(233, 161, 59, 0.14); border-color: rgba(242, 180, 92, 0.55); }
  }
  @keyframes g-block-grow {
    0%, 28%, 100% { transform: scale(1); }
    50%, 74% { transform: scale(1.05); }
  }
  .g-frame i { animation: g-fill-in 7.5s ease-in-out infinite; }
  .g-frame i:nth-child(2) { animation-delay: 0.5s; }
  .g-frame i:nth-child(3) { animation-delay: 1s; }
  .g-frame i:nth-child(4) { animation-delay: 1.5s; }
  .g-out i { animation: g-block-grow 7.5s ease-in-out infinite; }
  .g-out i:nth-child(1) { animation-delay: 1.6s; }
  .g-out i:nth-child(2) { animation-delay: 2.1s; }
  .g-out i:nth-child(3) { animation-delay: 2.6s; }

  /* ── 屏 03 · CARD 03：自己部署。和 CARD 01/02 同一套章节语言，不再单独做纸卡。 ── */
  .deploy {
    padding: 24px 0 88px;
  }
  .deploy .section-head {
    margin-bottom: 30px;
  }
  .deploy-gate {
    display: grid;
    justify-items: center;
    gap: 12px;
    padding: 22px 26px;
    background: var(--color-surface);
    border: 1px solid var(--color-border);
    border-radius: 4px;
  }
  .gate-qr {
    width: 176px;
    height: 176px;
    padding: 8px;
    background: #fff;
    border-radius: 4px;
  }
  .gate-qr img {
    display: block;
    width: 100%;
    height: 100%;
  }
  .gate-label {
    margin: 0;
    font-family: var(--font-mono);
    font-size: 11px;
    letter-spacing: 0.12em;
    color: var(--color-primary-strong);
  }

  /* ── 屏 04 · CARD 04：实景体验。和 CARD 01-03 同一套章节语言；
       场景卡沿用档案卡材质(surface + 1px border,无投影),hover 走站内通用语言。 ── */
  .live {
    padding: 8px 0 88px;
  }
  .live .section-head {
    margin-bottom: 30px;
  }
  .live-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 14px;
  }
  .live-card {
    display: grid;
    gap: 10px;
    align-content: start;
    padding: 16px 18px 15px;
    border: 1px solid var(--color-border);
    border-radius: 4px;
    background: var(--color-surface);
    color: inherit;
    text-decoration: none;
    transition:
      border-color 260ms var(--ease-out-quart),
      background-color 260ms var(--ease-out-quart);
  }
  .live-card:hover {
    border-color: var(--color-primary);
    background: var(--color-primary-soft);
  }
  .live-top {
    display: flex;
    justify-content: space-between;
    padding-bottom: 11px;
    border-bottom: 1px solid var(--color-border-weak);
    font-family: var(--font-mono);
    font-size: 10.5px;
    letter-spacing: 0.12em;
  }
  .live-no {
    color: var(--color-primary-strong);
  }
  .live-key {
    color: var(--color-text-muted);
  }
  .live-name {
    font-size: 15.5px;
    font-weight: 600;
    line-height: 1.35;
    letter-spacing: 0.01em;
    color: var(--color-text);
  }
  .live-desc {
    font-size: 13px;
    line-height: 1.65;
    color: var(--color-text-secondary);
  }
  .live-enter {
    margin-top: 2px;
    font-size: 12.5px;
    color: var(--color-text-muted);
    transition: color 260ms var(--ease-out-quart);
  }
  .live-enter code {
    font-family: var(--font-mono);
    font-size: 12px;
    color: var(--color-text);
  }
  .live-card:hover .live-enter,
  .live-card:hover .live-enter code {
    color: var(--color-primary-strong);
  }

  /* ── 屏 05 · 尾卡：紧凑，不占整屏 ────────────────────────────────── */
  .cta {
    padding: 24px 0 72px;
  }
  .cta .tail-card {
    max-width: 760px;
    padding: 28px 44px 36px;
    text-align: center;
  }
  .cta .tail-card .card-meta {
    margin-bottom: 18px;
    text-align: left;
  }
  .tail-run {
    margin: 0 0 4px;
    font-family: 'PJ Display', var(--font-ui);
    font-weight: 900;
    font-size: 56px;
    line-height: 1;
    letter-spacing: 0.14em;
    color: var(--color-paper-ink);
  }
  .tail-title {
    font-family: 'PJ Display', var(--font-ui);
    font-weight: 900;
    font-size: 36px;
    letter-spacing: -0.01em;
    margin: 0 0 10px;
  }
  /* 尾卡不再有副标题:按钮行自己承担标题之后的呼吸(与 h2 下边距折叠后
     实际 24px,CDP 实测)。.tail-sub 的共享样式仍由 paper.css 提供给 /docs、/assistant。 */
  .tail-btns {
    display: flex;
    justify-content: center;
    flex-wrap: wrap;
    gap: 12px;
    margin-top: 24px;
  }
  .tail-contact {
    margin-top: 28px;
    padding-top: 20px;
    border-top: 1px solid var(--color-paper-line);
  }
  .tail-contact-title {
    margin: 0 0 12px;
    font-size: 12px;
    letter-spacing: 0.08em;
    color: var(--color-paper-ink-2);
  }
  .tail-contact-row {
    display: flex;
    justify-content: center;
    flex-wrap: wrap;
    gap: 10px 26px;
    font-family: var(--font-mono);
    font-size: 13px;
    color: var(--color-paper-ink);
  }
  .tail-contact-row a {
    color: inherit;
    text-decoration: none;
    border-bottom: 1px solid transparent;
  }
  .tail-contact-row a:hover {
    border-bottom-color: var(--color-paper-ink);
  }
  .tail-contact-label {
    font-family: var(--font-ui);
    font-size: 12px;
    color: var(--color-paper-ink-2);
    margin-right: 6px;
  }

  /* ── 断点：900 收成单列，720 收紧内边距 ───────────────────────────── */
  @media (max-width: 900px) {
    .proof {
      grid-template-columns: minmax(0, 1fr);
      gap: 28px;
    }
    .hero-mark {
      display: none;
    }
    .proof .detail {
      max-width: 560px;
    }
    .rule,
    .rule.flip {
      grid-template-columns: minmax(0, 1fr);
      gap: 24px;
      padding: 30px 0 34px;
    }
    .rule.flip .rule-text {
      order: 1;
    }
    .rule.flip .rule-art {
      order: 2;
      margin: 0;
    }
    .rule-art,
    .rule:nth-child(3) .rule-art {
      height: 152px;
    }
  }
  @media (max-width: 720px) {
    .wrap {
      padding: 0 20px;
    }
    .hero {
      padding-top: 32px;
    }
    .hero-card {
      padding: 20px 22px 24px;
    }
    .card-meta {
      font-size: 9px;
      letter-spacing: 0.1em;
    }
    .card-meta-mid {
      display: none;
    }
    .hero-grid {
      padding: 28px 0 24px;
    }
    .hero-title {
      font-size: clamp(34px, 9vw, 48px);
    }
    .hero-desc {
      font-size: 15px;
    }
    .punch-grid,
    .punch-col {
      gap: 2px;
    }
    .punch-cap {
      font-size: 9px;
      letter-spacing: 0.08em;
    }
    .board-shot-body {
      padding: 8px;
    }
    .art-body {
      padding: 18px 16px;
      min-height: 0;
    }
    .detail-cap {
      flex-wrap: wrap;
      gap: 6px 10px;
      font-size: 10px;
    }
    .detail-cap .figure-src {
      margin-left: 0;
    }
    .proof {
      padding: 28px 0;
    }
    .proof-text h3,
    .rule h3 {
      font-size: 21px;
    }
    .rule-art {
      padding: 18px 16px;
    }
    .g-gate {
      gap: 8px;
    }
    .g-arrow {
      width: auto;
      min-width: 10px;
    }
    .g-doc,
    .g-pass {
      width: 40px;
      height: 52px;
    }
    .g-frame {
      grid-template-columns: repeat(2, 36px);
    }
    .g-out {
      grid-template-columns: repeat(3, 24px);
    }
    .cta .tail-card {
      padding: 22px 22px 28px;
    }
    .deploy-gate {
      padding: 22px;
    }
    .tail-run {
      font-size: 44px;
    }
    .tail-title {
      font-size: 28px;
    }
  }
</style>
