package com.mtdss.android.ui.common

/**
 * 进程级滚动位置记忆(field 2026-12-01 三修终版)。
 *
 * 根因链:when 块换分支 = 同组合位换组件类型 → remember/rememberSaveable/
 * rememberLazyListState 全灭 → BrowseViewModel(remember 创建)连带销毁 →
 * 前两修挂的 scrollMemory 全在错误生存层。
 *
 * 本对象生存期 = App 进程(冷启清零,可接受);键 = 屏面身份 + 路径,
 * 每屏各记各的。
 */
object ScrollMemory {
    private val positions = mutableMapOf<String, Int>()

    fun save(screenId: String, path: String, firstVisibleIndex: Int) {
        positions["$screenId:$path"] = firstVisibleIndex
    }

    fun restore(screenId: String, path: String): Int =
        positions["$screenId:$path"] ?: 0
}
