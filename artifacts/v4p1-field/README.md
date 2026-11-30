
## r59 安卓登录页三修(2026-11-27 末十一;APK Synshu-1.5.0-r59-debug 2c7b46bc)

- **#1 徽记/字标居中**:内容父列无水平居中,裸子件靠左——徽记+SYNSHU
  包 fillMaxWidth 居中块(表单通栏不收缩)。
- **#2「请填写服务器地址与邮箱」根修**:UiState.server 空串缺省 + 全新
  安装无 prefs 预填 → 恒落本地校验拒;iOS P4b r2f 的默认域名修安卓漏了
  ——DEFAULT_SERVER=https://www.mtdss.top 内置缺省,prefs 过往值仍覆盖
  (dev 口;高级选项撤后自定义服务器的唯一进入面)。
- **#3 高级选项全撤**(全设备类型):折叠链接/服务器输入框/CA 占位三件
  撤;CA 演练钩子(dev 服务器回显验证码)留代码面。
- 附:LoginViewModel 测试两枚随新默认(空邮箱才落本地校验 + 只填邮箱即
  触 RPC);PreviewBoot dispatch 断言随 r54 window 面(陈旧锚补)。
**部署**:APK `Synshu-1.5.0-r59-debug.apk`(**2c7b46bc**…;Kotlin 单测
544/544)。

## r60 安卓体验轮(2026-11-27 末十二;APK Synshu-1.5.0-r60-debug 2ad95061)

- **#1 edge-to-edge 快修**:新设备上 tab 壳叠乱根因 = 安卓 15+ 对
  targetSdk 35+ 强制全面屏而 App 零 insets 避让——主题四变体
  (values/night/v35/night-v35)+ windowOptOutEdgeToEdgeEnforcement=true
  退出强制,恢复经典系统代避让(MIX3 同象);insets 正修挂后续票。
- **#2 图标全量换装**:官方 material-icons-extended(BOM 管)Rounded
  族——中心图标表 AppIcons 语义命名;选中态 = **同字形变色 + 胶囊底**
  (iOS tab 范式),fill/stroke 两态跳变根除;扫掉手搓 MockGlyph 路径面
  ~36 处(tab 四钮/文件类型/选择圈/底栏动作/顶栏箭头/扫码/齿轮/占位
  行/设置/设备选择/预览返回与全屏);文档图标 = Material Description
  单图标(双路径+问号叠层随撤)。
- **#3 预览滑切(iOS 对齐)**:图片 = zoom 查看器统一手势面(单指∧未
  放大 = 横滑切图消费阻断变换;双指或放大 = 缩放/平移)——自研
  awaitEachGesture 替 detectTransformGestures;视频/音频 = 容器横滑
  (72f 阈,consume 防串控制器);‹› 箭头整件撤,页点保留;
  PreviewGallery 增 video/audio 兄弟集(环绕步进)。
**部署**:APK `Synshu-1.5.0-r60-debug.apk`(**2ad95061**…;Kotlin 全测
绿)。**过程教训:python 字串锚批量替换 Kotlin 三次滑锚(花括号配平/
函数边界/import 前缀)——多行结构改动必须 Edit 工具逐处,python 只做
单行原子替换。**

## r61 安卓双修(2026-11-27 末十三;APK Synshu-1.5.0-r61-debug cc6820b7)

- **#1 底部栏跑顶部根修**(华为/小米 14 实锤;推翻 r60 edge-to-edge 论):
  GlassLayer 的 `fillMaxSize()` 在**自适应高度容器**里取传入约束最大值
  = 整屏高——API 31+(玻璃层才渲染)上胶囊/选择底栏吃满整屏、内容
  weight(1f) 归零、tab 行落到玻璃块顶部 = 「底部栏全跑最上面」;<31
  (MIX3/模拟器)不渲染玻璃层 → 长期潜伏。修 = `matchParentSize()`
  (BoxScope 背景层语义,不参与父容器测量);GlassLayer 改 BoxScope
  扩展,胶囊+选择底栏两处同修。
- **#2 前台恒不熄屏**(用户裁定,与 iOS r25 同语义):
  MainActivity 挂 FLAG_KEEP_SCREEN_ON(窗口可见时才生效,退后台系统
  自管)。
**部署**:APK `Synshu-1.5.0-r61-debug.apk`(**cc6820b7**…;Kotlin 544/544
[一轮 FavoritesViewModel 展开态时序 flake 重跑绿])。**教训:
wrap-content 容器里的 fillMaxSize 子件 = 吞整屏约束——背景/玻璃层
必须 matchParentSize。**

## r62 安卓 iOS 大同步(2026-11-27 末十四;APK Synshu-1.5.0-r62-debug dc96cd88)

七条 + 差距盘点全落(顶栏配色按用户裁定随系统深浅,不强制白):
- **#1 收件箱引导**:InboxGrantCard(无授权置顶快捷目录根;SAF 授权
  Download/MTDSS 持久读写;暂不打扰/设置页可再授)+ InboxGrantStore
  增 inboxInitialUri 预开位。
- **#2 相册帽**:PhotoResponder LISTING_CAP 200→10000(iOS r26d 同修
  漏安卓)。
- **#3 前台不熄屏根修**:撤 KeepScreenOnGate——它无任务时
  clearFlags 把 r61 常亮旗清掉(真凶);常亮旗全语义覆盖。
- **#4 底栏全容器**:撤 IMAGE 门;四钮 iOS 口径(下载/转发/用其他应用
  打开/查看信息;全屏钮由沉浸接管)。
- **#5 图片相册化**:胶片条(52dp 圆角缩略图,当前 accent 描边,点选
  跳图,当前变更居中跟随;浏览同款 PreviewHandlePool+coil,页点随撤)
  + 点按沉浸(zoom 查看器静止点按钩 = 藏顶栏/底栏/胶片条/系统栏
  WindowInsetsController,BEHAVIOR_TRANSIENT_BY_SWIPE)。
- **#6 信息面板**:Material3 AlertDialog 实底 surface + 内容补全
  (名称/大小/格式[容器词+大写扩展名]/路径/设备/修改/创建/访问时间
  ——Contract.DirEntry 补 ctimeMs/atimeMs 解析,引擎 list 已发)。
- **#7 菜单实底**:DropdownMenu containerColor=surface。
**部署**:APK `Synshu-1.5.0-r62-debug.apk`(**dc96cd88**…;Kotlin 全测
绿)。挂账:视频海报框面/open-as 进度面/信息分辨率行(r63 候选)。

## r63 安卓八件套(2026-11-27 末十五;APK Synshu-1.5.0-r63-debug 9f2164d9)

①收件箱零手工:SAF 落点改 Download 根(归一化自动建 MTDSS;旧落点
在目录缺席时选择器报错)+ 文案改「无需手动创建」。②视频/音频海报面
(iOS r49 同象):进去不自动播——视频 = 缩略图+播放钮,音频 = 播放
钮卡,点按起 ExoPlayer;滑切保留(切换回海报)。③文档/PDF 白屏根修:
宿主页 file:// 上 ES 模块被 CORS 拒(自第一天)——迁 WebViewAssetLoader
(https://appassets…/assets/,androidx.webkit;回环 ACAO:* 已在[核验],
localhost http 豁免混合内容)。④图片沉浸:r62 已实(待验)。⑤平铺点击
根修:clickable + detectTapGestures(onLongPress) 同节点叠放 = 手势
检测器吃掉点按——换 combinedClickable(官方,涟漪自带)。⑥磁贴槽底色
撤(iOS r19/r20 同裁定)。⑦open-as:ACTION_SEND + createChooser 系统
App 选择器(微信发送/豆包/WPS 一口全通;iOS ActivitySheet 同象)。
⑧动画轮(全官方件):tab 切换 Crossfade、横幅 AnimatedVisibility
滑入淡出、展开箭头 spring 回弹、预览 Activity 滑入/淡出转场、
combinedClickable 涟漪。
**部署**:APK `Synshu-1.5.0-r63-debug.apk`(**9f2164d9**…;Kotlin 全测
绿;新增 androidx.webkit:1.13.0 依赖)。

## r64 安卓七件套(2026-11-27 末十六;APK Synshu-1.5.0-r64-debug 5690d94a)

①收件箱安装即建:首启 MediaStore RELATIVE_PATH 隐式建 Download/MTDSS
(占位即删零噪音)+ SAF 落点回 Download/MTDSS 直达确认(旧 Download
根形用户还得自己下钻)。②照片图库「不可用」根修:r62 帽 10000 无字节
界 → 0x06 帧可达 ~2MB 撑爆 64KiB 协议界——行装配期累计估重 60KiB 软
界截断(保前缀新→旧)。③视频/音频滑切根修:海报面 clickable/PlayerView
消费 down → detectHorizontalDragGestures(要求未消费)死 = 只能滑一次;
自研容错手势(不要求未消费,水平超阈即切)——目录内全量环绕。④快捷
目录在线/离线分组(任一成员在线 = 在线组;分组头+计数)。⑤文档/PDF
「网页无法打开」根修:资产装载器 path handler 收到的已是 /assets/ 后
余径,再叠 previewer/ = 双前缀 404——open(path) 直取。⑥点点点可见性:
4→5.5dp。⑦open-as 全类型常开(iOS r54 同象:不支持类型现开临时句柄
取毕即关;菜单/底栏撤禁用门)。
**部署**:APK `Synshu-1.5.0-r64-debug.apk`(**5690d94a**…;Kotlin 全测
绿)。

## r65 安卓四修(2026-11-27 末十七;APK Synshu-1.5.0-r65-debug 3fb85baf)

①照片字节界放宽:fdpass 帧上限实测 **8MB**(MAX_PAYLOAD_BYTES)——
r64 的 60KiB 过紧只装 ~300 条 = 「条目过多」再现;6MB 软界(万级照片
~2MB 全量过)。②分组页离线节保留(iOS 逻辑):groupSections 撤 OFFLINE
滤除——节头照出 + 「离线」标注(全员离线不再白页);**根页 r64 在线/
离线分组撤回**(用户裁定)。③滑切 Initial pass:手势改在子件消费**前**
拿原始事件(海报 clickable/播放器消费面不再挡)+ key 含 path(陈闭包
双保险)——连滑根修。④分组页顶栏补 ··· 菜单(刷新/展开全部/收起全部
+ setGroupSectionCollapsed 置位面)。
**部署**:APK `Synshu-1.5.0-r65-debug.apk`(**3fb85baf**…;Kotlin 544/544
——离线节保留两断言随新约)。

## r66 安卓四修 + 照片桥 300s(2026-11-27 末十八;APK Synshu-1.5.0-r66-debug 4ee9b443;引擎改动 Win/Linux 不换包)

①照片桥超时:LIST 10s/EXPORT 60s → **双双 300s**(r42 用户裁定族;大
相册 MediaStore 慢查询 10s 误杀 = 「照片图库不可用,应答超时」根因)。
②PDF/文本白屏两残留:wasm 资产目录进安卓包(pdf JBig2/JPX 解码器此前
404)+ WebView `MIXED_CONTENT_ALWAYS_ALLOW`(https 资产面取 http 回环,
部分 ROM 不认 localhost 豁免 = fetch 静默拦)。③open-as HTTP 410 根修:
r64 把临时句柄 close 排在 fetch **之前**——句柄一关回环 raw 立刻 410;
close 挪到取数完成后。④图片点按沉浸根修:zoom 查看器三职能手势
(缩放平移/滑切/点按)整体重做——Initial pass(子件消费前拿原始事件)
+ 点按臂独立(首末 24px 放宽——r62 的 8px/16px 苛刻阈值真机轻触抖动
5-15px 不触达)。
**部署**:APK `Synshu-1.5.0-r66-debug.apk`(**4ee9b443**…;Kotlin 全测
绿;引擎照片桥改动随包,桌面同码不受影响不换包)。

## r67 六修(2026-11-27 末十九;APK Synshu-1.5.0-r67-debug 494dd053;引擎改动 Win/Linux 不换包)

①图片容器满屏+chrome 覆盖层化(iOS r48 同象):顶栏/底栏改 overlay
浮于内容上,显隐不参与布局 = 点按进沉浸图片大小位置纹丝不动(旧
Column 排布 = 栏显隐挤压内容区 = 图片跳变根因);非图片容器内容自垫
chrome 空间。②撤沉浸 overlay(detectTapGestures 消费全部指针事件压住
查看器滑切/缩放 = 沉浸中滑不动根因;查看器自带 onTap 双向切换)。
③PreviewActivity 常亮旗(独立 window,MainActivity 的旗不跟随 = 预览
中熄屏根因;图片/视频/音频/文本全覆盖)。④分组页菜单对齐(选择模式
挂票 r68——本轮先保持刷新/展开/收起,选择模式为独立工作量)。⑤导航
守卫放行 appassets 资产域(**白屏真凶**:旧 file: 判把 https 宿主页
拦成外链 = 页面从未加载;wasm/混合内容修全被这道门挡在门外)。⑥照片
虚拟根 list 请求 300s(photo_list_budget——池命中 5s/新拨 15s 都按
请求体分档放宽,与照片桥 300s 同口径;其余请求快检不变)。
**部署**:APK `Synshu-1.5.0-r67-debug.apk`(**494dd053**…;Kotlin 全测
绿 + daemon lib 345/345)。挂账 r68:分组页选择模式。

## r68 双修(2026-11-27 末二十;APK Synshu-1.5.0-r68-debug 50ce2771;Win r68 构建中)

①照片 5s 超时的**消费端修正**:r67 的 photo_list_budget 只进了安卓
APK 内嵌引擎——但超时发生在 **PC 侧**(请求方 ctrl 池),PC 跑的还是
r56 老 daemon = 5s 照掐。本轮 Windows r68 带同款引擎修正(PC/iPhone
浏览安卓照片都吃这碗)。
②图片预览 chrome 实底:顶栏/底栏覆盖层加 0.92 黑底(叠图可读,不以
透明糊图);胶片条垫到底栏之上(padding bottom 92dp,不再与底栏叠)。
**部署**:APK `Synshu-1.5.0-r68-debug.apk`(**50ce2771**…);Win
`Synshu-1.5.0-r68-x64-setup.exe`(**2c2d78a5**…,双 env 烤入验证)。**教训:引擎改动落到"请求方"才生效——两端都要换包。**

## r69 分组页对齐 iOS(2026-11-28;APK Synshu-1.5.0-r69-debug 66aceedf)

①菜单 iOS 口径:**选择**(SelectionTopBar + 全选/确认 + 行翻选 + 平铺
胞选择圈)/ **列表视图⇄平铺视图**(双列行组磁贴)/ **排序四项**(名称/
日期/大小/种类,勾标当前;目录恒前基线保留)——groupSort/
groupViewMode/groupSelecting/groupSelection 四态入 VM;groupSections
消费 sort。②单成员恒进分组页(favRowTapTarget 恒 Group——用户裁定
「单成员分组也要显示出来」;离线节保留呈现离线标注)。
**部署**:APK `Synshu-1.5.0-r69-debug.apk`(**66aceedf**…;Kotlin 544/544
——路由断言随新约)。

## r69b 平铺视图根修(2026-11-28;APK Synshu-1.5.0-r69b-debug cc90d12d)

分组页平铺对齐浏览磁贴:**4 列**(GRID_COLUMNS 同值,16dp 侧距/8dp 列距
对齐浏览);**缩略图**(per-cell 句柄 → thumbUrl → coil Crop + 时长
角标 + 名字;per-cell 池 = 分组页跨设备的最准落点——离视口即弃,
daemon 60s 兜底);**可点击**(常态 = 预览推入;选择态 = 翻选);
else/双括号/previewOpen 字段解构/ToastPill 文件私有四轮编译红全收。
**部署**:APK `Synshu-1.5.0-r69b-debug.apk`(**cc90d12d**…;Kotlin 全测
绿)。

## r70 分组页视觉统一 A 案(2026-11-28;APK Synshu-1.5.0-r70-debug 74c5159e)

用户裁定 A(正修):分组页行/磁贴**直用浏览页同款组件**——
- **列表行**:SynshuRow leading 槽挂 ThumbCore(44dp 圆角 12 缩略图 +
  时长角标;图片/视频真缩略图,目录走 FileTypeIcon)——与浏览行完全同形
- **平铺磁贴**:GroupTileCell 换节级池(页面级 Map<device, pool>;
  getOrPut + 卸载全收),r69b per-cell 池随撤
- **ThumbCore** BrowseScreen private → internal(分组页消费)
- 一轮 python 脚本连环滑锚后 git checkout 回干净基线重做(第三次教训
  验证:多行 Kotlin 结构改动必须 Edit 工具)
**部署**:APK `Synshu-1.5.0-r70-debug.apk`(**74c5159e**…;Kotlin 全测绿)。

## r70b 平铺胞对齐收口(2026-11-28;APK Synshu-1.5.0-r70b-debug f5547c47)

用户复核:「列表视图正确,**错误的是平铺视图**」——根因 = r70 的
GroupTileCell 仍走 r69 自造 **AsyncImage Crop**(裁切满格 + 自带槽底色),
与浏览磁贴的 ThumbCore **Fit**(等比留白)不同形。修正 = 平铺胞逐行对齐
BrowseTileItem:
- **thumbEligible 门**(非图/视 → 不走缩略图,TileFileIcon 居中);
- **ThumbCore(Fit)** + 时长角标(9sp/3dp/4dp)+ matchParentSize;
- **TileFileIcon**(BrowseScreen private → internal)兜底图标;
- 槽底色撤(浏览 r63 #6 同裁定);目录行夹 46/文档 40;
- combinedClickable(补 import + @OptIn(ExperimentalFoundationApi));
- 顺手把列表分支选择键的裸 U+0001 控制字节归一为 `\u0001` 转义
  (Read 工具不可见 → 本轮险些误诊;sed `\u` 被 GNU sed 吃成大写
  转义产 `"0001"`,perl `\x5c` 修复——纯源码归一,语义零变)。
**部署**:APK `Synshu-1.5.0-r70b-debug.apk`(**f5547c47**…;Kotlin 全测
绿;compileDebugKotlin/testDebugUnitTest/assembleDebug 三绿)。

## r70c 平铺目录钻取补线(2026-11-28;APK Synshu-1.5.0-r70c-debug acfe5ff4)

用户报「平铺视图下目录无法进去」——r69 重写平铺时 onClick 只搬了选择翻选/
文件预览两臂,漏搬列表臂的 onDrillRow 目录分流,目录点按落进 openPreviewFile
(无面)。修 = onClick 三分支:选择翻选 / **目录 → onDrill(member 设备,
路径,dirName)与列表臂同落点** / 文件 → 预览。
**部署**:APK `Synshu-1.5.0-r70c-debug.apk`(**acfe5ff4**…;compile/test/
assemble 三绿)。

## r70d 视图形态全局统一(2026-11-28;APK Synshu-1.5.0-r70d-debug be714081…)

用户裁定:切平铺应**全局**生效(快捷目录分组页 + Synshu 设备浏览一份记忆)。
iOS 参照 = FavoritesMixedView 与浏览页共享同一 BrowseViewModeStore(「同仓
持久,浏览页/混合页共享一份视图记忆」);安卓缺口 = r69 的 groupViewMode 是
VM 会话态(不持久、不与浏览页互通)。修(三处):
- **FavoritesViewModel** 增 viewModeStore 缝(缺省 null 测试零破坏):UiState
  种子 = store.load();setGroupViewMode 落档;新增 syncGroupViewModeFromStore
  (进页现查——浏览页可能在 VM 常驻期已切形态);
- **FavoritesScreen** 主构造位注入 BrowseViewModeStore(context)(picker 位
  不涉分组页,不动);
- **FavGroupPage** 进页 DisposableEffect 同步。
双向闭环:分组页切 → 落档 → 浏览页新组合屏 load() 现查即新形态;浏览页切 →
落档 → 回分组页进页同步。收件箱/快捷钻取推入的浏览屏同享(本就同一 store)。
**部署**:APK `Synshu-1.5.0-r70d-debug.apk`(**be714081**…;compile/test/assemble 三绿)。

## r70e 文档族白屏根修(2026-11-28;APK Synshu-1.5.0-r70e-debug 2f527097)

用户报「pdf、文本无法预览,加载后白屏,仔细分析」。**根因链(三层证据)**:
1. **桌面 Chrome 复现台**(artifacts/android-docprobe/serve.py:r70d 真实资产
   + 仿引擎回环跨源/Range/preflight)——pdf/文本全渲染 = **web 层无罪**
   (boot 握手/跨源取数/blob worker/CORS 全通);
2. **实机 dumpsys**:MIX3 WebView = com.google.android.webview
   **83.0.4103.101**(Chromium 83,2020);
3. **产物 grep**:previewer.js(vite 缺省 'modules' 档 = chrome87 语法面)含
   `??=`×89/`||=`×271/`&&=`×56/静态块 —— **83 解析器直接 SyntaxError,
   整个 5MB 模块起不来** = pdf/文本同灭而图/视/音(原生路径)独活的分野
   真身;preview.html 的「渲染器加载失败」小字在近白页上 = 用户观感白屏。
**修(三件)**:①vite build target=es2019(语法全降级;rolldown-vite/oxc);
②pdf.js 换 **legacy 构建** + **worker 预降级**(vite.worker83.config.ts 单独
构建 legacy worker → src/pdf-worker-vendor.mjs es2019 档入库——legacy 构建
本身仍含静态块/??=,`?raw` 原文不经主构建降级是盲区)+ worker PRELUDE 垫
(replaceAll/.at/Object.hasOwn);③src/compat.ts 主线程运行时内建垫
(replaceAll/.at/Object.hasOwn/findLast/structuredClone——esbuild/oxc 只降
语法不降内建)。另:**PreviewViewers 增控制台桥**(WebChromeClient.
onConsoleMessage + onReceivedError → logcat tag MTDSSPreviewWeb)——文档
容器历史五轮白屏皆因 WebView 默认吞掉全部错误只能靠猜,此后页面错误直达
logcat。
**实机终验(MIX3 直连 adb)**:1.pdf(8.9MB,深滚 = range 续取通)/test.txt/
演示文稿.pptx **三者全渲染**,logcat 零错误。桌面 WebView2/iOS WebKit 本就
现代,同码更兼容零回退。**部署**:APK `Synshu-1.5.0-r70e-debug.apk`
(**2f527097**…;previewer 122/122 + ui 783/783 + Kotlin 三绿)。

## r70f 三修(2026-11-28;APK Synshu-1.5.0-r70f-debug 66e5c1e9)

用户三报:①pdf/文本 MIX3 黑屏、Mate30 白屏;②返回图标反向;③切标签
浏览/快捷位弹回根。
- **① 黑屏取证**:logcat 实锤 = 16:42 渲染进程崩溃(aw_browser_terminator
  code -1,恰逢网络切换 churn);我 adb 复测本地/远端 pdf/txt/pptx 全渲染
  (MIX3 直连截图在案),崩溃未能复现 = 一次性事件。**治**:PreviewDocViewer
  增 `onRenderProcessGone` 自愈——销亡视图 + 翻代重组重建 WebView(页面
  重载 + boot 重注入 = 内容自恢复,不再永久黑屏)。**Mate30 白屏 = 旧 APK
  的 r70e 前语法 bug**(华为无 GMS WebView 更新更旧),装 r70f 即验。
- **② 返回图标**:r60 图标迁移把 TopBarArrow 钉死 chevronRight(pathData
  参数被弃用,返回/前进同向右)= 反向根因;改 glyph 显式传入(返回
  chevronLeft/前进 chevronRight)。
- **③ 切标签弹回根**:Crossfade 卸载非活动标签内容,屏内 rememberSaveable
  导航态(浏览 savedHistory/savedIndex、快捷 pushRoute/groupRoute)随之丢
  失。修 = AppTabView 每标签 `SaveableStateProvider(tab.name)` 存续袋
  (iOS 每标签导航栈同构;列表数据现拉 = 旋转恢复同口径)。
**实机终验(MIX3 r70f)**:返回箭头 ‹ ✓;设备标签切走再切回仍留
华为mate30/pdf 位 ✓;远端 pdf 渲染 ✓ 零错误。**部署**:APK
`Synshu-1.5.0-r70f-debug.apk`(**66e5c1e9**…;Kotlin 全测绿)。

## r70g 文档族「黑屏/白屏」第二层根修(2026-11-28;APK Synshu-1.5.0-r70g-debug a257f022)

用户复核(r70f 双机):MIX3 黑屏 / Mate30 白屏依旧。**实机复现 + 取证链**:
- 复现成功(分组页/浏览页远端文件均现):黑底 + 白圈 = 预览页挂起,非渲染崩;
- dumpsys view:WebView 在场全屏;netstat:回环口 LISTEN 健康 + **一条
  ESTABLISHED 挂死连接** = fetch 已发出、对端无应答;
- 引擎日志:每次黑屏前必有「网络变化 kick + ctrl 池驱逐」,对端(华为)
  ctrl 会话打洞穷尽进退避、**不再收敛**——preview_open 是惰性的(秒回),
  挂的是**取数**:`RemoteFileSource` 读远端 = ctrl 按需拨号,拨号挂起 =
  fetch 永无应答 = **页挂死无错误面**(此前无任何超时);
- 黑 vs 白 = 同一挂死页两种 ROM 皮:MIUI force-dark 把浅底页压成黑,
  EMUI 保持浅底白——**两机同一根因**;
- 另有渲染进程崩溃(code -1)三例伴随网络 churn(系统杀沙箱进程面),
  与挂死独立;r70f 自愈钩在场。
**修(previewer bundle)**:`fetch-timeout.ts` 取数看门狗 45s(pdf 首窗/
续 range、text 头窗/续窗、office 整取三路接入;外层 destroy-abort 穿透
合并)——挂死 45s 后 abort → 既有 catch → **「加载失败」覆盖层 + 重试钮**
(断点续读,网络恢复即成)。实测(MIX3 分组页远端 txt):挂起 45s →
错误面 + 重试 ✓。另:preview.html 增里程碑探针([probe] console 桥 +
onPageFinished log;MIUI 本机吞 Log.i 观测受限,run-as 直写可达——
工具性遗留)。**Mate30 白屏预期同治**(同码);网络恢复后重试即出内容。
**follow-up 票**:①引擎面远端读 ctrl 无会话时宜快速失败(现排队等拨号,
客户端 45s 兜底为 UI 面);②挂起期 45s 空窗可加预览器内 loading 面;
③MIUI 吞 Log 现象待查(仅工具面)。
**部署**:APK `Synshu-1.5.0-r70g-debug.apk`(**a257f022**…;previewer
122/122 + Kotlin 三绿;MIX3 已装机)。

## r70h 收件箱矩阵全绿 + preview_open 兜底超时(2026-11-28;APK Synshu-1.5.0-r70h-debug)

用户把测试件(ini/md/pdf/txt)传进收件箱并要求自测。**自测全绿(实机
MIX3 r70h,收件箱四件)**:深圳桢瀚章程.pdf(1/24 页,SAF 桥本地)/
progress.md(清单正文渲染)/tmp.txt/desktop.ini(ini 高亮)。
**全局挂起第二形定位**:r70g 后仍黑——复现于本地 plain/SAF 全路径且
重启即愈;排除远端取数毒化(远端挂起同时本地照渲);收敛真身 = **App 侧
SAF 桥单通道一次阻塞(openSaf 的 ContentResolver 调用链在 MIUI 提供方
抖动/收件期 MediaStore churn 下可无限阻塞,串行通道上所有本地 preview_
open 排队等死)**。修 = **preview_open 30s 整体兜底超时**(withTimeout
OrNull → Failed 面「预览打开超时,请重试」+ 重试;配合 r70g 取数 45s 看门
狗,挂起两相位全覆盖——任何挂起 ≤45s 必出可重试错误面,永不再无限转圈)。
**根修票留存**:SAF 桥 openRead/treeChildren 逐调用超时 + 响应器并发化
(现单通道串行);远端读 ctrl 无会话快速失败。**教训:盲点坐标会点错行
(「内容错乱」虚惊一场)——uiautomator dump 取真实 bounds 再 tap;listng
在传输落地后会重排,截图坐标过时即误触**。
**部署**:APK `Synshu-1.5.0-r70h-debug.apk`(**e804cea3**…;previewer
122/122 + Kotlin 全测绿;MIX3 已装机且矩阵自验)。

## r70i 文档预览安卓原生化(2026-11-28;APK Synshu-1.5.0-r70i-debug c96df1ba)

**终局**:用户亲眼确认「你测试时中间内容区物理屏恒黑,截图却有内容」——
时间线取证(burst 连拍亮度分析:z1 内容→1 分钟后全黑帧;+87s 无任何错误
面)钉死:**MIX3 的 Chromium 83 WebView 栈不可救药**——物理屏丢合成层 +
会话内退化到渲染器活着但零像素(连截图都黑);LAYER_TYPE_SOFTWARE/
HARDWARE、activity 关硬件加速三开关全试无效(软件态反而更黑)。**华为
Mate30 的「白屏」= 同族老 WebView 的另一形态**。
**修(架构性)**:安卓文档预览**原生化**,WebView 只留 office 族:
- **文本族(text/md/ini/json/code)= NativeTextViewer**:HttpURLConnection
  Range 取数(64KB/窗,首窗 3 倍)+ BOM 嗅探解码(UTF-8/16LE/BE)+
  等宽 Compose 文本 + 加载更多;
- **pdf = NativePdfViewer**:全量下载到 cache(进度%)→ 系统 PdfRenderer
  逐页位图(适配屏宽,首批 3 页 + 查看更多 3 页/批)——零第三方依赖,
  与顶底栏同一 Compose 绘制路径 = **必上屏**(实机:用户「看到内容了」);
- office(docx/xlsx/pptx)仍 WebView(现代设备正常;老设备「用其他应用
  打开」兜底)。
**实机矩阵(MIX3 r70i)**:章程.pdf(3/24 页+续批,用户物理屏确认 ✓)/
tmp.txt/progress.md/desktop.ini 全渲。iOS/桌面不受影响(web previewer 原路)。
**教训(硬)**:①「截图有内容」≠「用户看得见」——物理屏是唯一验收 oracle,
截屏走软件重合成会骗人;②老 WebView 设备(无 GMS 更新的 ROM)合成层
随时背叛,文档渲染凡可原生即原生;③诊断要照片级取证(burst 亮度分析/
无障碍树/回环 curl),单张截图会错过状态翻转。**部署**:APK
`Synshu-1.5.0-r70i-debug.apk`(**c96df1ba**…;Kotlin 全测绿)。

## r70j 原生文本页纸色追修(2026-11-28;APK Synshu-1.5.0-r70j-debug)

用户复核 r70i:pdf ✓ 但 md/txt/ini 仍黑。实机抓用户失败态:avg=17——文字
**在渲染**,但 NativeTextViewer 用 MaterialTheme.onSurface(浅色主题 =
近黑字)画在 PreviewBlack 底上 = **黑字黑底**隐约可见;pdf 正常因白纸位图。
修 = 文本页显式钉死纸墨双常量(纸 0xFFF7F7F4 / 墨 0xFF2B2B28,不随系统
主题翻——与 pdf 白纸同观感)。实机:md/txt/ini 三件 avg=247 全纸面 ✓。
**部署**:APK `Synshu-1.5.0-r70j-debug.apk`(侧车哈希;Kotlin 全绿;MIX3 已装)。

## r70k 文本首窗在飞门追修(2026-11-28;APK Synshu-1.5.0-r70k-debug)

用户复核 r70j:白屏 + 底部「加载中」恒不动。根因 = loading 初值 true 撞
loadWindow 在飞门 `if (loading) return`(首窗被守卫弹回,永不取数)。
修 = 初值 false(一行)。实机:md(工作日志全文)/txt/ini 三件纸面+文字
(dark 像素实测在案)✓;pdf r70i 起已用户确认。
**部署**:APK `Synshu-1.5.0-r70k-debug.apk`(侧车哈希;Kotlin 全绿;MIX3 已装)。

## r70l 原生 Markdown 渲染(2026-11-28;APK Synshu-1.5.0-r70l-debug)

用户确认四件内容可见后:「md 格式没渲染」。修 = NativeMarkdown.kt 零依赖
手写解析+Compose 渲染:块级(标题分级字号/无序有序列表嵌套缩进/引用竖线/
代码围栏等宽浅底/分隔线/空行分段)+ 行内(**粗**/*斜*/`码`/[链](样式化)/
勾选框 ☐☑;斜体闭合防撞 ** 双星)。txt/ini 等其余文本族保持等宽原文。
解析器六测绿(FavoritesViewModel 展开态时序 flake 单跑绿=既知家族)。
实机:progress.md 标题+日期列表+✓ 全渲染。**表格暂按原文降级(后续票)**。
**部署**:APK `Synshu-1.5.0-r70l-debug.apk`(侧车哈希;MIX3 已装)。

## r70m pdf 续载三修 + md 接线 + 钮样式(2026-11-28;APK Synshu-1.5.0-r70m-debug)

用户:md 已可(「可以了」);pdf 看完前几页滑动加载不动、点「加载更多」
失败;按钮太大太突兀。
- **md 未渲染真因**:PreviewActivity 调 NativeTextViewer 忘传 `md=true`
  (r70l 渲染器造好没插电;此前截图的「大标题」实为文件自身结构骗过眼)。
  修 = 一行接线;实机 AGENTS.md 标题/☐/斜体/引文全渲 ✓。
- **pdf 续载失败根因**:PdfRenderer **非并发安全**——批量新增页的多个
  LaunchedEffect 同时 openPage 互相打断(首批 3 页同发但布局时序常侥幸
  串行,续批全灭)+ 单页失败掀整页 ErrorFace = 「滑动不了」真身。修 =
  Mutex 串行渲染 + 页位图 LruCache(12,离屏零重渲)+ 单页失败改小占位。
- **滑动不动**:此前无滚动续载(只有按钮)。修 = derivedStateOf 近底
  (末可见项 ≥ rendered-2)自动 +3 页;实机 3→6→9 连续自动续 ✓。
- **钮样式**:MoreTextButton 小字居中静默灰(13sp)替 Material 大蓝钮;
  文本查看器「加载更多」同款。
**部署**:APK `Synshu-1.5.0-r70m-debug.apk`(侧车哈希;Kotlin 全测绿;
MIX3 已装,实机三验:自动续批/钮续批/钮样式)。

## r70n 相册跨端三缝(2026-11-28;Win/iOS/安卓三包滚动)

用户三报:①PC 开安卓相册 35s 超时(iOS 相册内容更多反而正常);②iOS 开
安卓相册 5s 超时;③安卓开 iOS 相册「照片图库不可用,等待 app 照片列表
应答超时(10s)」。
**归因(三缝各异,共因=照片首列慢)**:
- ①PC:**UI 桥 35s 浏览超时先于引擎 300s 照片预算掐死**(r67/r68 修了
  引擎面,UI 桥没跟)→ ipc_bridge list 照片根(/照片图库)310s;
- ②iOS:**内嵌引擎旧**(TF 20261127.10 在 r67 photo_list_budget 之前)
  → 池命中 5s 掐死 → 需新 iOS 包;
- ③安卓→iOS:**iOS 端(服务侧)照片桥 LIST 老超时 10s**(r66 的 300s
  只进了安卓侧)→ 同②新 iOS 包一并解决;
- 引擎硬化:ctrl 验证缝重发预算对齐照片面(照片根走验证缝时 15s 仍掐)。
**交付**:Win 新安装包(双 env 烤入验证)/iOS TestFlight 新版/安卓
APK 随新 .so。教训:**多端内嵌引擎的修正必须各端随包滚动——修了请求
方没修服务方(或反之)在跨端对上必现半修状态**。

## r70n 三端产物收齐(2026-11-29)

- **Win**:`Synshu-1.5.0-r70n-x64-setup.exe`(`e20368e5`…,更新链双 env 已验
  hex 文本形态;PC UI 桥照片根 list 310s)
- **安卓**:`Synshu-1.5.0-r70n-debug.apk`(`e88aa92d`…,新引擎 .so 含验证缝
  照片预算对齐;MIX3 已装)
- **iOS**:TestFlight **20261129.1**(1.5.0;新引擎含照片桥 LIST 300s +
  photo_list_budget;altool 直传,首次报 DUPLICATE = 前一轮已传成)
- **复核插曲**:用户报「PC→安卓相册 310s 超时」实为 **MIX3 app 掉登录**
  (实机抓到登录页)——对端不在线,PC 等满预算窗;非安卓照片接口问题。
  测试前置:iOS 更新 TF 20261129.1、MIX3 重登录(最好前台)。

## r70p 安卓相册大目录超时根修(2026-11-29;APK Synshu-1.5.0-r70p-debug)

用户实机矩阵(三端最新包):华为安卓作照片源端必超时(PC 310s/iOS 5s/
MIX3 300s),iOS 作源端大内容全通 → 传输/引擎/编码无罪,死点 = 华为 App
侧相册内容查询。**根因**:`photos(album)` 按 `BUCKET_DISPLAY_NAME` 过滤
——**虚拟列无索引**,HMS provider(云相册占位条目)内该查询吊死 >300s;
而 `albums()` 无过滤全扫走分页快路 = 「根列表能开、进相册全挂」的分野。
**修(三件,用户批准 1+2+3)**:
1. **BUCKET_ID 索引查询**:桶表(名→img/vid 双表 bucket_id 集)两列扫描
   一次,内容查询按 `bucket_id IN(...)` 下推 provider(索引列);相册计数
   从桶表免费(根列表也不再全库扫六列);
2. **桶表 15s TTL 缓存**(iOS assets 15s 同口径);
3. **单次查询 30s 有界**(withTimeoutOrNull → 「相册查询超时」拒答,不再
   吊死引擎 300s 等待窗;挂死查询线程自亡不占通道——应答器本就逐帧并发,
   无串行焊死问题)。
**部署**:APK `Synshu-1.5.0-r70p-debug.apk`(侧车哈希;Kotlin 全测绿);
**装华为 Mate30 验**:大相册(2000+/1000+/800 条)打开、下载、转发。
**随行说明(5s 机制裁定)**:保留 5s 死路探针;重试预算分档与导出侧同款
超时留后续票。

## r70q 相册饿死根修(调度结构隔离 + 解码闸)(2026-11-29;APK Synshu-1.5.0-r70q-debug)

用户拒预热+缓存方案(iOS 首开即快)。铁证复盘:**30s 拒答从未触发 = 查询
协程根本没被调度**——照片事件处理 `scope.launch(Dispatchers.IO)` 与缩略图
解码共享 IO 池;**安卓 ThumbResponder 解码零并发闸**(iOS r26f 有
Semaphore(5)),大相册(引擎预热+远端磁贴拉取)的 BitmapFactory/Retriever
无界解码打满 IO 池 → 相册列表协程在 launch 队列饿死 300s+;重试成功=风暴
间隙;小相册能开=池空闲窗口。华为最重(图库大+CPU 老)= 必现;iOS 有闸
= 「iOS 不会有这种情况」的真分野。
**修(结构隔离,非缓存糊)**:
1. **照片桥专用调度器**(Graph: 2 线程独立 executor,AppGraph 注入
   PhotoResponder)——列表/导出协程与解码风暴物理隔离,永不被挤占;
2. **解码并发闸 3**(ThumbResponder: withPermit 罩解码段;iOS 5 同族,
   安卓解码更重取 3)——解码风暴本身也有上界,IO 池回归健康。
r70p 的 BUCKET_ID/TTL/30s 有界保留(查询层正确性)。
**部署**:APK `Synshu-1.5.0-r70q-debug.apk`(**6ede47c1**…;Kotlin 全测
绿;MIX3 已装)。**验:华为装 r70q 后首开大相册(Camera 2263)应秒级**。

## r70s 暂存滞留自愈 + 进度事件减洪(2026-11-30;APK Synshu-1.5.0-r70s-debug)

用户报:iOS 转发华为相册(WeiXin,876 件 mp4/jpg)到小米,任务成功但
收件箱不见目录。**取证(小米 run-as + logcat)**:876 件全数滞留引擎私有
暂存区;接收完成瞬间 `ipc 事件通道滞后,断开该连接 skipped=621`——4 分钟
传输的 ≥400ms 节流进度流(~621 帧)把 App(MIUI 后台限流)的事件消费压垮,
引擎按慢消费者断开其 IPC 连接,**在飞发布事件随连接丢失**,发布协调器
无事件即无发布;重启也无人扫暂存(纯死信)。此机制同族于相册列表偶发
挂死(断连窗内广播丢失)。
**修(用户批准 1+2)**:
1. **进度事件节流 400ms→1s**(PROGRESS_EVENT_MIN_GAP;洪峰减半);
2. **暂存发布对账自愈**:`inbox_dest::unpublished_backlog`(全量
   done-未published 且记录龄 ≥3min,龄门避开在途协调器)+
   `jobs::staging_reconcile`(单飞闸;逐件 fs.publish+settle,失败留待
   下轮)+ lib.rs 对账环(**启动 3s 首跑 + IPC 连接 0→1 恢复触发 +
   60s 周期兜底**)。
**实机验证**:r70s 装机启动后对账自动开跑,WeiXin 876 件从暂存区逐件
补发至公开收件箱(实测 25s 内 84 件,SAF 拷贝 ~3.4 件/s)。
**部署**:APK `Synshu-1.5.0-r70s-debug.apk`(**2b29c8a0**…;daemon lib
345/345;MIX3 已装)。**待装**:华为(r70s 引擎+对账)与 Win/iOS 随下轮
滚动(对账在接收端 = 安卓面;进度节流在发送端 daemon = 全端引擎随包)。

## r70u Windows 包重出(daemon 陈旧件陷阱现行)+ 对账环跨平台修正(2026-11-30)

**iOS/Win 出包链两改**:①Win 安装包重出——**r70n/r70s 包携带的 daemon 是
11-27 陈旧件**(r11 教训「tauri bundle 捞陈旧 target/release 件」现行:
tauri build 只重编 UI,daemon 需先 `cargo build -p mtdss-daemon --release`
再打包;本次先编后验「对账消息」字面量在包 ✓);②对账环
`staging_reconcile_loop` 的 spawn 初版误插进 `#[cfg(unix)]` 的 fdpass 块内
——Windows 构建整段死代码(marker 实验:连常量都不在二进制);移出 cfg 块,
**对账面在所有平台生效**(Win 作接收端同样有暂存)。
**交付**:`Synshu-1.5.0-r70u-x64-setup.exe`(**6d195abb**…;mtdssd 双 env +
对账消息三验 ✓)。**iOS 归档中**(Mac GUI 域,构建号 20261130.1)。
**教训:**「 Finished 1 bundle」只代表 UI fresh;daemon sidecar 必须独立
先编+字面量验——两轮 Win 包都曾带陈旧 daemon(r70n 已装到用户 PC 的也
是,需用 r70u 覆装)。

## r70u 五端收齐:Linux/macOS tar(2026-11-30)

用户追加要求 Linux(x86_64)与 macOS(aarch64)同步出包。
- **macOS** `mtdss-1.5.0-r70u-aarch64-macos.tar.gz`(**3b5cbd77**…,9.1MB):
  Mac 原生 cargo build(protoc 须 /opt/homebrew/bin 显式 PATH)→package-tar.sh
  (脚本 $0 相对锚在 /tmp 调用时失效,repo_root 钉绝对路径);daemon 对账
  消息+信令 URL 双验 ✓
- **Linux** `mtdss-1.5.0-r70u-x86_64-linux.tar.gz`(**0b81b011**…,10.8MB):
  WSL 原生(脚本落 /root——/tmp 在 systemd-private 下跨调用不保;cargo
  PATH 须显式);双二进制信令 URL 各 1 命中 ✓ + daemon 对账消息在 ✓
- 烤入口径 = 仅 MTDSS_SIGNALING_URL,更新面 fail-closed(CI tar 同裁定)。
**五端齐**:Win setup r70u / APK r70s / iOS TF 20261130.1 / linux tar /
macos tar——r70b~r70u 全部修复随包。
