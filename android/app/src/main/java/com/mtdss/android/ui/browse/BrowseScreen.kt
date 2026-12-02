package com.mtdss.android.ui.browse

import androidx.activity.compose.BackHandler
import androidx.compose.foundation.background
import androidx.compose.foundation.ExperimentalFoundationApi
import androidx.compose.foundation.clickable
import androidx.compose.foundation.combinedClickable
import androidx.compose.foundation.gestures.detectTapGestures
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.aspectRatio
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.rememberLazyListState
import androidx.compose.foundation.lazy.grid.GridCells
import androidx.compose.foundation.lazy.grid.GridItemSpan
import androidx.compose.foundation.lazy.grid.LazyVerticalGrid
import androidx.compose.foundation.lazy.grid.items
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.AlertDialog
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.pulltorefresh.PullToRefreshBox
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableIntStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.layout.ContentScale
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.TextUnit
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import coil.compose.AsyncImage
import coil.request.CachePolicy
import coil.request.ImageRequest
import com.mtdss.android.ui.common.AppIcons
import com.mtdss.android.ui.common.VectorGlyph
import com.mtdss.android.Graph
import com.mtdss.android.ipc.DirEntry
import com.mtdss.android.ipc.DirectoryDevice
import com.mtdss.android.ipc.ListResult
import com.mtdss.android.ui.preview.PreviewActivity
import com.mtdss.android.ui.preview.PreviewGallery
import com.mtdss.android.ui.common.ActionGlyph
import com.mtdss.android.ui.common.ActionGlyphKind
import com.mtdss.android.ui.common.CHECK_BOLD_PATH
import com.mtdss.android.ui.common.CenterTopBar
import com.mtdss.android.ui.common.DevicePickerSheet
import com.mtdss.android.ui.common.DOC_BODY_PATH
import com.mtdss.android.ui.common.DOC_FOLD_PATH
import com.mtdss.android.ui.common.FileTypeIcon
import com.mtdss.android.ui.common.LocalTopBarMenuClose
import com.mtdss.android.ui.common.MockGlyph
import com.mtdss.android.ui.common.SearchField
import com.mtdss.android.ui.common.SelectionActionBar
import com.mtdss.android.ui.common.SelectionCircle
import com.mtdss.android.ui.common.SelectionTopBar
import com.mtdss.android.ui.common.SwipeActionSpec
import com.mtdss.android.ui.common.SwipeRevealRow
import com.mtdss.android.ui.common.SynshuGlyphs
import com.mtdss.android.ui.common.SynshuRow
import com.mtdss.android.ui.common.SynshuSelectionAction
import com.mtdss.android.ui.common.entrySubtitle
import com.mtdss.android.ui.theme.SynshuSemantic
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.launch

/**
 * 浏览屏(spec docs/superpowers/specs/2026-11-08-mtdss-v3p4-android-design.md
 * §3-4 远端浏览页 / §2.2 浏览模板全套;iOS BrowseView.swift 逐项镜像):
 * 顶栏(双箭头 + 绝对居中标题中截断「设备名 | 目录名」+ 「···」= 选择 +
 * 排序单选勾)→ 搜索框 → 通栏行(SynshuRow:选圈列/展开钮/图标/副文)
 * → 「N 项(已截断)」尾注;长按 0.4s 进选择模式;下拉刷新;错误态
 * 「无法加载目录」+ 重试遮列表;加载态。
 *
 * **选择模式**(Ruling O):顶栏换 全选/N 项/蓝圈确认,壳藏胶囊底栏
 * (selectionHidden 经 [onSelectionChange] 上提到壳);底部动作条 远端 =
 * [下载, 转发](+ 删除受 BrowseGates 门)/ 纯目录多选追加「快捷」;
 * **确认 = 只退出无副作用**——操作仅自底栏/左滑发起(先捕获 selectedEntries
 * 再退出)。
 *
 * 行左滑(iOS NativeSwipeActions 同构,自绘皮肤无全滑逐钮确认):远端行 =
 * [下载, 转发] + 删除(受门),目录行追加「快捷」;删除红底/其余蓝底,
 * 白图标;动作 = 单条目走与选择模式同一收口。
 *
 * 动作收口:发送/转发/下载经 VM——sendItems 按浏览档分档(远端 = remote_copy
 * 转发滤来源经弹层 excluding;本地收件箱 = 路径形态 upload,T23),下载直达
 * 收件箱哨兵;删除入居中确认(文件夹形文案三分支);发起成功
 * toast「已开始 N 项 · 进度见传输列表」(进度归传输列表)。
 *
 * [onAddFavorite] = V3-3 T18「快捷」回调(swipe 目录行单条 / 底栏纯目录
 * 多选 → 快捷目录 picker);null 缺省 = 不出「快捷」且出集走既有 actions
 * (T10 快捷目录 tab 落 FavoritePickerSheet 后接线)。
 */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun BrowseScreen(
    graph: Graph,
    device: DirectoryDevice,
    onBack: () -> Unit,
    onSelectionChange: (Boolean) -> Unit = {},
    onAddFavorite: ((List<DirEntry>) -> Unit)? = null,
    /** 浏览根路径种子(缺省 "" = 卷列表;成员目录直入 = 目标路径,T10)。 */
    rootPath: String = "",
    /** 根目录标题种子(缺省 = 设备名/设备 id;成员目录直入 = 目录显示名)。 */
    rootTitle: String? = null,
    /** 对端设备名(标题「设备名 | 目录名」;缺省 = 设备名/id 兜底与 T7 旧形
     * 逐字一致;成员直入传 null = 单段口径)。 */
    deviceName: String? = device.name ?: device.deviceId,
    /** 浏览档(动作集分档;成员直入 = 按成员设备与本机比对,T10)。 */
    isRemote: Boolean = true,
    /**
     * 本机列表接管缝(V3-4 T14 收件箱 SAF 真面):非 null 直通 VM——全部
     * 列表拉取走此(ServeResponder.listInbox 的 SAF 面),repo.list 不触;
     * 动作面仍走 repo 既有流。缺省 null = 引擎列表(远端/既有形态零变化)。
     */
    lister: (suspend (String) -> Result<ListResult>)? = null,
) {
    val scope = remember { CoroutineScope(SupervisorJob() + Dispatchers.Main.immediate) }
    DisposableEffect(Unit) {
        onDispose {
            scope.cancel()
            onSelectionChange(false) // 卸载(登出/弹回)时壳藏胶囊复位
        }
    }

    // 浏览位存续(评审 fix round 1;manifest 无 configChanges,旋转重建 VM,
    // repo 既有形态 = 旧浏览屏 rememberSaveable 位置 + 重挂重拉,位置不丢
    // 是底线):历史栈 + 游标持久化,VM 构造种子恢复,listing 现拉
    // (iOS 旋转不丢态同杆对齐;iOS 推入新 StateObject = 重拉同构)。
    var savedHistory by rememberSaveable { mutableStateOf(listOf<String>()) }
    var savedIndex by rememberSaveable { mutableIntStateOf(0) }

    val vm = remember(device.deviceId, rootPath) {
        BrowseViewModel(
            deviceId = device.deviceId,
            rootPath = rootPath,
            rootTitle = rootTitle ?: device.name ?: device.deviceId,
            deviceName = deviceName,
            isRemote = isRemote,
            repo = graph.repo,
            scope = scope,
            gates = graph.settings.gates,
            initialHistory = savedHistory,
            initialHistoryIndex = savedIndex,
            lister = lister,
        )
    }
    val state by vm.state.collectAsState()

    // 初次进页拉浏览根;旋转恢复 = 按恢复位现拉(错误态不自动重拉,重试承担)
    LaunchedEffect(vm) {
        if (vm.state.value.entries.isEmpty() && vm.state.value.errorText == null && !vm.state.value.loading) {
            if (savedHistory.isEmpty()) vm.loadRoot() else vm.reload()
        }
    }
    // 导航写回:VM 重建(旋转/进程恢复)时按栈恢复位置
    LaunchedEffect(state.path) {
        val (h, i) = vm.historySnapshot()
        savedHistory = h
        savedIndex = i
    }

    // 选择模式 → 壳藏胶囊(T5 selectionHidden 消费面)
    LaunchedEffect(state.isSelecting) { onSelectionChange(state.isSelecting) }

    // 系统返回 = 页面回退(spec §2.2):选择中退选择;历史内 goBack;浏览根弹回设备标签根
    BackHandler {
        when {
            state.isSelecting -> vm.exitSelection()
            state.canGoBack -> vm.goBack()
            else -> onBack()
        }
    }

    // 确认后待发送/转发的选择集(non-null → 选设备弹层;iOS PickedSelection
    // 同构;SEND/SHARE 与 FORWARD 同一捕获面,分档归 VM.sendItems,T23)
    var pickedForForward by remember { mutableStateOf<List<DirEntry>?>(null) }
    // 待确认删除请求(选择删除/行滑删同一收口;iOS DeleteRequest 同构)
    var deleteRequest by remember { mutableStateOf<DeleteRequest?>(null) }
    // 动作发起反馈胶囊(R3 #3:发起即 toast,进度归传输列表)
    var toast by remember { mutableStateOf<String?>(null) }
    LaunchedEffect(state.startedCount) {
        state.startedCount?.let {
            toast = "已开始 $it 项 · 进度见传输列表"
            vm.clearFeedback()
        }
    }
    LaunchedEffect(toast) {
        toast?.let {
            delay(2200)
            toast = null
        }
    }

    // 行面列表(R4 I1 取数上提):body 作用域现算行树——此前 items() 内联
    // vm.visibleRows,PullToRefreshBox content λ 被组合记忆跳过(expandedPaths
    // 变更不重入该作用域),行内展开后子行永不渲染(实机取证:旋转在 item
    // 作用域更新而列表结构恒旧;VM 面单测绿、UI 面结构冻结)。上提后行树随
    // body 重组现算,展开/收起/导航即时投影。
    val rows = vm.visibleRows

    // 文件行点按 = 全屏预览推入(V4-1 T23;T22 留白接线):图库切换集 =
    // 同深度连续切片的图片类([PreviewGallery.siblingFiles]),iOS 文件行
    // 为叶的安卓预览落点。
    val context = LocalContext.current
    fun openPreview(entry: DirEntry) {
        val idx = rows.indexOfFirst { it.id == entry.path }
        PreviewActivity.start(
            context = context,
            deviceId = device.deviceId,
            isRemote = isRemote,
            deviceLabel = deviceName ?: device.name ?: device.deviceId,
            entry = entry,
            siblings = PreviewGallery.siblingFiles(rows, idx).filter { !it.isDir },
        )
    }

    // 视图形态(V4-1 T22:列表默认;「⋮」切换平铺/列表)——rememberSaveable
    // 管旋转,graph.browseViewMode(SharedPreferences "browse")管跨次进页;
    // 种子经 load() 现查档(档值不冻结在 Graph 构造,fix round 1 #1——
    // 本屏推入前他屏切换过形态也立即同形)。
    var viewMode by rememberSaveable { mutableStateOf(graph.browseViewMode.load()) }

    // ── 滚动位置记忆(field 2026-12-01:进目录再返回,列表回顶)────────────
    // ── 滚动位置记忆(field 终版:initial-position 出生 + key(path))──────
    // iOS NavigationStack push/pop 保证列表从不离开视图层级(位置天然
    // 保留);安卓 when 块替换 = 前页销毁 → 需要「从正确位置出生」而非
    // 「渲染到 0 再 scrollToItem 闪跳」(用户可见闪烁根因)。
    // rememberLazyListState(initialFirstVisibleItemIndex) = 首帧即定位;
    // key(path) = 路径变更新建 state(钻入=0 出生,返回=记忆位出生)。
    val scrollScreenId = "browse:${device.deviceId}:${rootPath}"
    val browseListState = androidx.compose.runtime.key(state.path) {
        androidx.compose.foundation.lazy.rememberLazyListState(
            initialFirstVisibleItemIndex = com.mtdss.android.ui.common.ScrollMemory.restore(scrollScreenId, state.path),
        )
    }
    val browseGridState = androidx.compose.runtime.key(state.path) {
        androidx.compose.foundation.lazy.grid.rememberLazyGridState(
            initialFirstVisibleItemIndex = com.mtdss.android.ui.common.ScrollMemory.restore(scrollScreenId, state.path),
        )
    }

    // 持续记录(两形态各自;index ≥ 0 全记——滚回顶也覆写)
    LaunchedEffect(state.path) {
        if (viewMode == BrowseViewMode.TILES) {
            androidx.compose.runtime.snapshotFlow { browseGridState.firstVisibleItemIndex }
                .collect { index ->
                    if (state.entries.isNotEmpty() && index >= 0) {
                        com.mtdss.android.ui.common.ScrollMemory.save(scrollScreenId, state.path, index)
                    }
                }
        } else {
            androidx.compose.runtime.snapshotFlow { browseListState.firstVisibleItemIndex }
                .collect { index ->
                    if (state.entries.isNotEmpty() && index >= 0) {
                        com.mtdss.android.ui.common.ScrollMemory.save(scrollScreenId, state.path, index)
                    }
                }
        }
    }


    // 缩略图句柄池(V4-1 T22):行/磁贴逐条目 preview_open(在场)+ close
    // (离场),池随屏面 device 级 remember;卸载全量收口。远端浏览 = 对端
    // id + size/mtime 快照(句柄时变键);本机浏览 = device_id 缺省(引擎
    // 本机臂)。
    val thumbPool = remember(device.deviceId) {
        PreviewHandlePool(
            open = { entry ->
                graph.repo.previewOpen(
                    deviceId = if (isRemote) device.deviceId else null,
                    path = entry.path,
                    mtimeMs = entry.mtimeMs,
                    size = entry.size,
                )
            },
            close = { handle -> graph.repo.previewClose(handle) },
        )
    }
    DisposableEffect(device.deviceId) {
        onDispose {
            // NonCancellable:卸载序 = 行级收口先跑、屏级 scope 后取消——
            // 排队的收口必须走完(泄漏底线;daemon 60s 空闲回收为终极兜底)
            scope.launch(NonCancellable) { thumbPool.releaseAll() }
        }
    }

    Box(Modifier.fillMaxSize().background(MaterialTheme.colorScheme.surface)) {
        Column(Modifier.fillMaxSize()) {
            if (state.isSelecting) {
                SelectionTopBar(
                    count = state.selection.size,
                    onSelectAll = vm::selectAll,
                    onConfirm = vm::confirmSelection,
                )
            } else {
                CenterTopBar(
                    title = vm.title,
                    // 返回:历史内 = 目录级后退;浏览根 = 弹回设备标签根(iOS onPopToRoot 同构)
                    onBack = { if (state.canGoBack) vm.goBack() else onBack() },
                    onForward = { vm.goForward() },
                    canForward = state.canGoForward,
                    menuContent = {
                        BrowseOverflowMenu(
                            sort = state.sort,
                            viewMode = viewMode,
                            onSelect = vm::enterSelection,
                            onSort = vm::setSort,
                            onToggleViewMode = {
                                val next = viewMode.other()
                                viewMode = next
                                graph.browseViewMode.save(next)
                            },
                        )
                    },
                )
            }
            // 搜索框(灰底圆角,按名称过滤当前列表;上下距 = iOS searchBar
            // top 4 / bottom 10 同值,G2 度量——此前贴顶栏零间距显「粗糙」)
            SearchField(
                text = state.searchText,
                onTextChange = vm::setSearchText,
                modifier = Modifier.padding(top = 4.dp, bottom = 10.dp),
            )

            when {
                // 错误态遮列表(iOS ContentUnavailableView 同构;T6 deferred minor ① 口径)
                state.errorText != null && state.entries.isEmpty() -> ErrorFace(
                    error = state.errorText ?: "",
                    onRetry = vm::reload,
                    modifier = Modifier.weight(1f),
                )

                state.loading && state.entries.isEmpty() -> Box(
                    Modifier.weight(1f).fillMaxWidth(),
                    contentAlignment = Alignment.Center,
                ) {
                    // 加载面统一(2026-12-02):阻塞级 = spinner + 「正在取数…」
                    // 三端同形(桌面/iOS 同款文案+位置)
                    Column(horizontalAlignment = Alignment.CenterHorizontally) {
                        CircularProgressIndicator()
                        Text(
                            "正在取数…",
                            modifier = Modifier.padding(top = 10.dp),
                            fontSize = 13.sp,
                            color = MaterialTheme.colorScheme.onSurfaceVariant,
                        )
                    }
                }

                else -> PullToRefreshBox(
                    isRefreshing = state.loading && state.entries.isNotEmpty(),
                    onRefresh = vm::reload,
                    modifier = Modifier.weight(1f).fillMaxWidth(),
                ) {
                    if (viewMode == BrowseViewMode.TILES) {
                        // 平铺(V4-1 T22 钦定 mockup mobile-tiles-v2:4 列磁贴,
                        // 16dp 侧距 / 8dp 列距;行数据与列表同源——visibleRows
                        // 投影含展开子级、排序/搜索/隐藏过滤全同,仅形态换)
                        LazyVerticalGrid(
                            columns = GridCells.Fixed(BrowseThumbs.GRID_COLUMNS),
                            state = browseGridState,
                            contentPadding = PaddingValues(
                                start = 16.dp, end = 16.dp, top = 4.dp, bottom = 14.dp,
                            ),
                            horizontalArrangement = Arrangement.spacedBy(8.dp),
                            verticalArrangement = Arrangement.spacedBy(10.dp),
                            modifier = Modifier.fillMaxSize(),
                        ) {
                            items(rows, key = { it.id }) { row ->
                                BrowseTileItem(
                                    row = row,
                                    state = state,
                                    vm = vm,
                                    pool = thumbPool,
                                    scope = scope,
                                    onOpenFile = ::openPreview,
                                )
                            }
                            // 尾注 = 整行跨列(列表同词面)
                            item(key = "item-count-footer", span = { GridItemSpan(maxLineSpan) }) {
                                FooterCount(count = vm.itemCount, truncated = state.truncated)
                            }
                        }
                    } else {
                        LazyColumn(Modifier.fillMaxSize(), state = browseListState) {
                            items(rows, key = { it.id }) { row ->
                                BrowseRowItem(
                                    row = row,
                                    state = state,
                                    vm = vm,
                                    isRemote = isRemote,
                                    allowRemoteDelete = state.allowRemoteDelete,
                                    pool = thumbPool,
                                    scope = scope,
                                    onAddFavorite = onAddFavorite,
                                    onDelete = { deleteRequest = it },
                                    onForward = { pickedForForward = it },
                                    onOpenFile = ::openPreview,
                                )
                            }
                            // 尾注 = 普通末行(iOS BrowseList 同取舍:原生左滑 > 沉底尾注)
                            item(key = "item-count-footer") {
                                FooterCount(count = vm.itemCount, truncated = state.truncated)
                            }
                        }
                    }
                }
            }

            // 选择模式底部动作条(远端 = 下载/转发 + 删除受门;纯目录多选追加「快捷」)
            if (state.isSelecting) {
                val selected = vm.selectedEntries
                val allDirs = selected.isNotEmpty() && selected.all { it.isDir }
                val actions = if (onAddFavorite != null) {
                    BrowseSelectionAction.dirSelectionActions(
                        isRemote = isRemote,
                        allDirs = allDirs,
                        allowRemoteDelete = state.allowRemoteDelete,
                    )
                } else {
                    BrowseSelectionAction.actions(isRemote = isRemote, allowRemoteDelete = state.allowRemoteDelete)
                }
                SelectionActionBar(
                    actions = actions.map { it.toBarAction() },
                    onAction = { action ->
                        when (action) {
                            // 分享/转发同形:捕获 → 退出选择 → 选设备弹层(Ruling O
                            // 次序;分档归 VM.sendItems,T23)
                            SynshuSelectionAction.Share, SynshuSelectionAction.Forward -> {
                                val items = vm.selectedEntries
                                if (items.isNotEmpty()) {
                                    vm.exitSelection()
                                    pickedForForward = items
                                }
                            }

                            SynshuSelectionAction.Delete -> {
                                val entries = vm.selectedEntries
                                if (entries.isNotEmpty()) {
                                    deleteRequest = DeleteRequest(
                                        paths = entries.map { it.path },
                                        folders = entries.count { it.isDir },
                                    )
                                }
                            }

                            SynshuSelectionAction.Download -> {
                                val entries = vm.selectedEntries
                                if (entries.isNotEmpty()) {
                                    vm.exitSelection()
                                    vm.download(entries.map { it.path })
                                }
                            }

                            // 底栏「快捷」:捕获选择集 → 退出选择模式 → onAddFavorite
                            SynshuSelectionAction.Favorite -> {
                                val entries = vm.selectedEntries
                                if (entries.isNotEmpty()) {
                                    vm.exitSelection()
                                    onAddFavorite?.invoke(entries)
                                }
                            }
                        }
                    },
                )
            }
        }

        // 动作发起反馈胶囊(iOS toast 同构:底部悬浮胶囊,自动消隐)
        toast?.let { text ->
            ToastPill(text, Modifier.align(Alignment.BottomCenter).padding(bottom = 64.dp))
        }
    }

    // 删除确认(R5b #9:居中 alert 破坏性确认;选择删除与行滑删同一收口)
    deleteRequest?.let { request ->
        AlertDialog(
            onDismissRequest = { deleteRequest = null },
            title = { Text(request.alertTitle) },
            text = { Text(request.alertMessage) },
            confirmButton = {
                TextButton(onClick = {
                    deleteRequest = null
                    if (vm.state.value.isSelecting) {
                        vm.deleteSelected()
                    } else {
                        vm.deletePaths(request.paths, reloadAfter = true)
                    }
                }) {
                    Text("删除", color = SynshuSemantic.Fail)
                }
            },
            dismissButton = {
                TextButton(onClick = { deleteRequest = null }) { Text("取消") }
            },
        )
    }

    // 操作失败(删除/下载/转发失败文案;iOS lastActionError alert 同构)
    state.lastActionError?.let { errorText ->
        AlertDialog(
            onDismissRequest = { vm.clearFeedback() },
            title = { Text("操作失败") },
            text = { Text(errorText) },
            confirmButton = {
                TextButton(onClick = { vm.clearFeedback() }) { Text("好") }
            },
        )
    }

    // 删除完成(部分失败明细;全成静默)——标题按结果翻面(field 实证
    // 2026-12-01:全数失败时标题仍「删除完成」= 误导)
    state.deleteNotice?.let { notice ->
        val allFailed = notice.startsWith("已删除 0 项")
        AlertDialog(
            onDismissRequest = { vm.clearFeedback() },
            title = { Text(if (allFailed) "删除失败" else "删除完成") },
            text = { Text(notice) },
            confirmButton = {
                TextButton(onClick = { vm.clearFeedback() }) { Text("好") }
            },
        )
    }

    // 发送/转发选设备弹层(SEND/SHARE 与 FORWARD 同一捕获面;传输分档归
    // VM.sendItems 单源——远端档 = remote_copy,本地档(收件箱)= 路径形态
    // upload,T23;转发滤来源设备 = daemon 拒 from==to 前置滤除)
    pickedForForward?.let { items ->
        DevicePickerSheet(
            graph = graph,
            title = if (isRemote) "转发 ${items.size} 项到…" else "发送 ${items.size} 项到…",
            excluding = device.deviceId,
            onPick = { target ->
                vm.sendItems(items.map { it.path }, to = target)
                pickedForForward = null
            },
        )
    }
}

/** VM 动作集 → 底栏钮(iOS SelectionBar.ActionKind(Action) 映射同构)。 */
private fun BrowseSelectionAction.toBarAction(): SynshuSelectionAction = when (this) {
    BrowseSelectionAction.SHARE -> SynshuSelectionAction.Share
    BrowseSelectionAction.DELETE -> SynshuSelectionAction.Delete
    BrowseSelectionAction.DOWNLOAD -> SynshuSelectionAction.Download
    BrowseSelectionAction.FORWARD -> SynshuSelectionAction.Forward
    BrowseSelectionAction.FAVORITE -> SynshuSelectionAction.Favorite
}

/** 「···」菜单 = 平铺/列表切换(V4-1 T22)+ 选择 + 排序单选勾(iOS
 *  overflowMenu 同构;点项后菜单自合;切换项词面 = 切往的另一形态)。 */
@Composable
private fun ColumnScope.BrowseOverflowMenu(
    sort: BrowseSort,
    viewMode: BrowseViewMode,
    onSelect: () -> Unit,
    onSort: (BrowseSort) -> Unit,
    onToggleViewMode: () -> Unit,
) {
    val closeMenu = LocalTopBarMenuClose.current
    DropdownMenuItem(
        text = { Text(if (viewMode == BrowseViewMode.LIST) "平铺视图" else "列表视图") },
        onClick = {
            closeMenu()
            onToggleViewMode()
        },
    )
    HorizontalDivider()
    DropdownMenuItem(
        text = { Text("选择") },
        onClick = {
            closeMenu()
            onSelect()
        },
    )
    HorizontalDivider()
    BrowseSort.entries.forEach { field ->
        DropdownMenuItem(
            text = { Text(field.label) },
            trailingIcon = if (field == sort) {
                { VectorGlyph(AppIcons.check, 14.dp, MaterialTheme.colorScheme.primary) }
            } else {
                null
            },
            onClick = {
                closeMenu()
                onSort(field)
            },
        )
    }
}

/**
 * 浏览行(SynshuRow + 行左滑自绘皮肤 + 长按 0.4s 进选择;iOS BrowseEntryRow
 * + NativeSwipeActions + simultaneousGesture(LongPress 0.4) 三件同位)。
 */
@Composable
private fun BrowseRowItem(
    row: BrowseRow,
    state: BrowseViewModel.UiState,
    vm: BrowseViewModel,
    isRemote: Boolean,
    allowRemoteDelete: Boolean,
    pool: PreviewHandlePool,
    scope: CoroutineScope,
    onAddFavorite: ((List<DirEntry>) -> Unit)?,
    onDelete: (DeleteRequest) -> Unit,
    onForward: (List<DirEntry>) -> Unit,
    onOpenFile: (DirEntry) -> Unit,
) {
    val entry = row.entry
    // 左滑动作集:选择态翻空集(滑面收,iOS 同构);远端档挂「快捷」时目录行追加
    val swipes = if (state.isSelecting) {
        emptyList()
    } else if (onAddFavorite != null) {
        BrowseSwipeAction.dirActions(entry, isRemote = isRemote, allowRemoteDelete = allowRemoteDelete)
    } else {
        BrowseSwipeAction.actions(isRemote = isRemote, allowRemoteDelete = allowRemoteDelete)
    }
    // 共用左滑皮肤(T8 提取至 common;下标映射回动作枚举)
    SwipeRevealRow(
        actions = swipes.map { it.toSwipeSpec() },
        onAction = { i ->
            when (swipes[i]) {
                // 单条目捕获进选设备弹层(发送/转发同一捕获面,分档归 VM;与
                // 选择模式同一收口)
                BrowseSwipeAction.SEND, BrowseSwipeAction.FORWARD -> onForward(listOf(entry))

                BrowseSwipeAction.DELETE -> onDelete(
                    DeleteRequest(paths = listOf(entry.path), folders = if (entry.isDir) 1 else 0),
                )

                BrowseSwipeAction.DOWNLOAD -> vm.download(listOf(entry.path))
                BrowseSwipeAction.FAVORITE -> onAddFavorite?.invoke(listOf(entry))
            }
        },
    ) {
        // 长按 0.4s 进选择(iOS simultaneousGesture(LongPress 0.4) 同构;
        // detectTapGestures 只收长按,短点由行内 clickable 照常处理)
        Box(
            Modifier.pointerInput(entry.path, state.isSelecting) {
                detectTapGestures(
                    onLongPress = {
                        if (!vm.state.value.isSelecting) vm.enterSelection()
                    },
                )
            },
        ) {
            SynshuRow(
                name = entry.name,
                isDir = entry.isDir,
                depth = row.depth,
                expanded = entry.path in state.expandedPaths,
                selecting = state.isSelecting,
                selected = entry.path in state.selection,
                onOpen = {
                    if (vm.state.value.isSelecting) {
                        vm.toggle(entry.path)
                    } else if (entry.isDir) {
                        vm.open(entry.path)
                    } else {
                        onOpenFile(entry) // 文件行点按 = 全屏预览(T22 留白接线,T23)
                    }
                },
                onToggleExpand = if (entry.isDir) {
                    { vm.toggleExpand(entry.path) }
                } else {
                    null
                },
                sub = entrySubtitle(entry.mtimeMs, entry.children?.toInt(), entry.size, entry.isDir),
                // 行首缩略图槽(V4-1 T22 钦定 mockup mobile-browse:图片/视频行
                // = 44dp 缩略图方图 + 视频时长角标;目录/文档 = null → 现行
                // FileTypeIcon 两形沿用)
                leading = if (BrowseThumbs.thumbEligible(entry.name, entry.isDir)) {
                    { BrowseThumb(entry = entry, pool = pool, scope = scope) }
                } else {
                    null
                },
            )
        }
    }
}

// ── 行左滑动作规格(spec §2.2「左滑动作」;皮肤件 = common SwipeRevealRow,
//        T8 自本页私有件提取共用)────────────────────────────────────────────

/**
 * 动作 → 左滑钮规格(iOS NativeSwipeActions swipeSpec 同构):删除红底/
 * 其余蓝底(spec §2.2),白图标经字形单源表 [ActionGlyphKind] 直取
 * (G3:canonical Material 24dp filled 统一 22dp;iOS 左滑/底栏同源同构)。
 */
@Composable
private fun BrowseSwipeAction.toSwipeSpec(): SwipeActionSpec = SwipeActionSpec(
    label = label,
    tint = if (this == BrowseSwipeAction.DELETE) SynshuSemantic.Fail else MaterialTheme.colorScheme.primary,
    glyph = {
        ActionGlyph(
            when (this@toSwipeSpec) {
                BrowseSwipeAction.SEND -> ActionGlyphKind.SEND
                BrowseSwipeAction.DELETE -> ActionGlyphKind.DELETE
                BrowseSwipeAction.DOWNLOAD -> ActionGlyphKind.DOWNLOAD
                BrowseSwipeAction.FORWARD -> ActionGlyphKind.FORWARD
                BrowseSwipeAction.FAVORITE -> ActionGlyphKind.FAVORITE
            },
            Color.White,
        )
    },
)

/** 动作发起反馈胶囊(iOS toast 同构:accent 85% 胶囊白字,自动消隐由宿主管)。 */
@Composable
private fun ToastPill(text: String, modifier: Modifier = Modifier) {
    Box(
        modifier
            .background(MaterialTheme.colorScheme.primary.copy(alpha = 0.85f), RoundedCornerShape(percent = 50))
            .padding(horizontal = 14.dp, vertical = 8.dp),
    ) {
        Text(text, color = Color.White, fontSize = 13.sp, maxLines = 1)
    }
}

/** 错误态遮列表(iOS「无法加载目录」+ 原因 + 重试,ContentUnavailableView 同构)。 */
@Composable
private fun ErrorFace(error: String, onRetry: () -> Unit, modifier: Modifier = Modifier) {
    Box(modifier.fillMaxWidth(), contentAlignment = Alignment.Center) {
        Column(horizontalAlignment = Alignment.CenterHorizontally) {
            Text("无法加载目录", color = MaterialTheme.colorScheme.onSurface, fontSize = 17.sp, fontWeight = FontWeight.SemiBold)
            Text(
                error,
                Modifier.padding(top = 6.dp, start = 24.dp, end = 24.dp),
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 13.sp,
                textAlign = TextAlign.Center,
            )
            TextButton(onClick = onRetry) { Text("重试") }
        }
    }
}

// ── 缩略图与平铺磁贴(V4-1 T22;钦定 mockup mobile-browse/mobile-tiles-v2)──

/** 「N 项(已截断)」尾注(列表/平铺两形态共用一行,词面不变)。 */
@Composable
private fun FooterCount(count: Int, truncated: Boolean) {
    Text(
        if (truncated) "$count 项(已截断)" else "$count 项",
        Modifier
            .fillMaxWidth()
            .padding(top = 10.dp, bottom = 14.dp),
        color = MaterialTheme.colorScheme.onSurfaceVariant,
        fontSize = 13.sp,
        textAlign = TextAlign.Center,
    )
}

/**
 * 行首缩略图槽(44dp 方图,圆角 12,灰底):视频角标 8sp(黑底白字圆角 2,
 * 内缩 2)——mockup mobile-browse Android 行逐值;等比缩放不裁切(确认点 ③
 * 长图等比);加载中/失败 = 现行类型图标打底。
 */
@Composable
private fun BrowseThumb(entry: DirEntry, pool: PreviewHandlePool, scope: CoroutineScope) {
    ThumbCore(
        entry = entry,
        pool = pool,
        scope = scope,
        contentScale = ContentScale.Fit,
        badge = BrowseThumbs.durationBadgeFor(entry.name, entry.durationSecs),
        badgeFont = 8.sp,
        badgeRadius = 2.dp,
        badgeInset = 2.dp,
        badgePadH = 3.dp,
        modifier = Modifier
            .size(44.dp)
            .clip(RoundedCornerShape(12.dp))
            .background(MaterialTheme.colorScheme.surfaceVariant),
        icon = {
            Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                FileTypeIcon(isDir = entry.isDir)
            }
        },
    )
}

/**
 * 平铺磁贴(V4-1 T22;mockup mobile-tiles-v2 Android 列):方磁贴(圆角 12
 * 灰底,图标/缩略图)+ 名字一行居中截断 11sp;图片/视频 = 缩略图 Fit + 视频
 * 时长角标(9sp,内缩 4);目录/文档 = 放大版现行字形(夹 46 / 文档 40)。
 * 行数据与列表同源(选择/排序/搜索全同),长按 0.4s 进选择、点按目录进
 * 目录与列表同源;行内展开/左滑不进磁贴形态(导航式进目录 = 文件管理器
 * 惯例,展开树语义属列表形态)。
 */
@Composable
@OptIn(ExperimentalFoundationApi::class)
private fun BrowseTileItem(
    row: BrowseRow,
    state: BrowseViewModel.UiState,
    vm: BrowseViewModel,
    pool: PreviewHandlePool,
    scope: CoroutineScope,
    onOpenFile: (DirEntry) -> Unit,
) {
    val entry = row.entry
    val selected = entry.path in state.selection
    Column(
        Modifier
            .fillMaxWidth()
            // r63 #5:combinedClickable(官方)——此前 clickable +
            // detectTapGestures(onLongPress) 同节点叠放,手势检测器先拿
            // 事件并消费 = 点按被吃(「平铺点击无反应」根因);长按与点按
            // 合一,自带涟漪
            .combinedClickable(
                onClick = {
                    if (state.isSelecting) {
                        vm.toggle(entry.path)
                    } else if (entry.isDir) {
                        vm.open(entry.path)
                    } else {
                        onOpenFile(entry) // 文件磁贴点按 = 全屏预览
                    }
                },
                onLongClick = {
                    if (!vm.state.value.isSelecting) vm.enterSelection()
                },
            ),
    ) {
        Box(
            Modifier
                .fillMaxWidth()
                .aspectRatio(1f)
                .clip(RoundedCornerShape(12.dp))
                // r63 #6:磁贴槽底色撤(iOS r19/r20 同裁定——选中高亮保留,常态无底
        ) {
            if (BrowseThumbs.thumbEligible(entry.name, entry.isDir)) {
                ThumbCore(
                    entry = entry,
                    pool = pool,
                    scope = scope,
                    contentScale = ContentScale.Fit,
                    badge = BrowseThumbs.durationBadgeFor(entry.name, entry.durationSecs),
                    badgeFont = 9.sp,
                    badgeRadius = 3.dp,
                    badgeInset = 4.dp,
                    badgePadH = 4.dp,
                    modifier = Modifier.matchParentSize(),
                    icon = {
                        Box(Modifier.fillMaxSize(), contentAlignment = Alignment.Center) {
                            TileFileIcon(entry)
                        }
                    },
                )
            } else {
                Box(Modifier.matchParentSize(), contentAlignment = Alignment.Center) {
                    TileFileIcon(entry)
                }
            }
            // 选择模式:勾圈盖磁贴左上(iOS 平铺选择同位)
            if (state.isSelecting) {
                SelectionCircle(
                    selected,
                    Modifier.align(Alignment.TopStart).padding(6.dp),
                )
            }
        }
        Text(
            entry.name,
            Modifier
                .fillMaxWidth()
                .padding(top = 4.dp),
            color = MaterialTheme.colorScheme.onSurface,
            fontSize = 11.sp,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
            textAlign = TextAlign.Center,
        )
    }
}

/** 磁贴图标(放大版现行字形,单一字形源不另铸):目录夹 46 / 灰文档+问号 40。 */
@Composable
internal fun TileFileIcon(entry: DirEntry) {
    if (entry.isDir) {
        VectorGlyph(AppIcons.fileDir, 46.dp, MaterialTheme.colorScheme.primary)
    } else {
        Box(Modifier.size(40.dp), contentAlignment = Alignment.Center) {
            VectorGlyph(AppIcons.fileDoc, 40.dp, MaterialTheme.colorScheme.onSurfaceVariant)
            // r60 #2:Description 单图标(双路径叠层随撤)
            Text(
                "?",
                color = MaterialTheme.colorScheme.onSurfaceVariant,
                fontSize = 16.sp,
                fontWeight = FontWeight.Bold,
                modifier = Modifier.padding(top = 8.dp),
            )
        }
    }
}

/**
 * 缩略图内容核(行槽/磁贴共用):回环 handle URL 就绪即图(Coil 直连,
 * `?t=` 令牌缝与桌面 previewer 同一面);等比缩放不裁切;加载中/失败 = 图标
 * 打底可见,成功隐去(防透明图透底);视频时长角标右下角(黑底 60% 白字)。
 *
 * 句柄生命周期:组合 = urlFor(+1);离场 = 在途 job 取消(池 ensureActive
 * 不入账)+ release(−1,归零 close)。收口 launch 挂 NonCancellable——
 * 屏面卸载时屏级 scope 已取消,离场收口必须走完(泄漏底线)。
 */
@Composable
internal fun ThumbCore(
    entry: DirEntry,
    pool: PreviewHandlePool,
    scope: CoroutineScope,
    contentScale: ContentScale,
    badge: String,
    badgeFont: TextUnit,
    badgeRadius: Dp,
    badgeInset: Dp,
    badgePadH: Dp,
    modifier: Modifier = Modifier,
    icon: @Composable () -> Unit,
) {
    var url by remember(entry.path) { mutableStateOf<String?>(null) }
    var loaded by remember(entry.path) { mutableStateOf(false) }
    DisposableEffect(entry.path) {
        val job = scope.launch { url = pool.urlFor(entry) }
        onDispose {
            job.cancel()
            scope.launch(NonCancellable) { pool.release(entry) }
        }
    }
    Box(modifier) {
        url?.let { u ->
            AsyncImage(
                model = ImageRequest.Builder(LocalContext.current)
                    .data(u)
                    // handle URL 短命(离场即 close),不落盘缓存;内存缓存
                    // 同 URL 键仍生效(复进视口零重拉)
                    .diskCachePolicy(CachePolicy.DISABLED)
                    .build(),
                contentDescription = null, // 行/磁贴语义已携条目名,免重复朗读
                modifier = Modifier.matchParentSize(),
                contentScale = contentScale,
                onSuccess = { loaded = true },
            )
        }
        if (!loaded) {
            Box(Modifier.matchParentSize()) { icon() }
        }
        if (badge.isNotEmpty()) {
            Text(
                badge,
                Modifier
                    .align(Alignment.BottomEnd)
                    .padding(badgeInset)
                    .background(Color.Black.copy(alpha = 0.6f), RoundedCornerShape(badgeRadius))
                    .padding(horizontal = badgePadH),
                color = Color.White,
                fontSize = badgeFont,
                maxLines = 1,
            )
        }
    }
}
