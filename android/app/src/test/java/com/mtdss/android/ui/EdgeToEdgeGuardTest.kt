package com.mtdss.android.ui

import org.junit.Assert.assertFalse
import org.junit.Test
import java.io.File

/** V4-1b T12(r60 挂票):edge-to-edge 正路守卫——v35 双变体主题的
 *  windowOptOutEdgeToEdgeEnforcement 退场钉面(安卓 16 起该 opt-out 被移除,
 *  强制上正路不可避;守卫读主题源文件文本,资源面在档即红)。 */
class EdgeToEdgeGuardTest {

    private fun themeFile(variant: String): File {
        // 单测 cwd = 模块目录(android/app);候选面兼容执行目录漂移
        val candidates = listOf(
            File("src/main/res/$variant/themes.xml"),
            File("android/app/src/main/res/$variant/themes.xml"),
        )
        return candidates.first { it.exists() }
    }

    @Test
    fun `v35 主题 opt-out 已退场`() {
        for (variant in listOf("values-v35", "values-night-v35")) {
            val text = themeFile(variant).readText()
            assertFalse(
                "$variant 的 windowOptOutEdgeToEdgeEnforcement 必须退场(T12 正路)",
                text.contains("windowOptOutEdgeToEdgeEnforcement"),
            )
        }
    }
}
