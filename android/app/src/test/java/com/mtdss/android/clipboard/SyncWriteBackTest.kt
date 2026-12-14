package com.mtdss.android.clipboard

import android.content.BroadcastReceiver
import android.content.ComponentName
import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.IntentSender
import android.content.ServiceConnection
import android.content.SharedPreferences
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.content.res.AssetManager
import android.content.res.Configuration
import android.content.res.Resources
import android.database.DatabaseErrorHandler
import android.graphics.Bitmap
import android.graphics.drawable.Drawable
import android.net.Uri
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.os.UserHandle
import android.view.Display
import com.mtdss.android.ipc.FakeDaemon
import com.mtdss.android.ipc.IpcClient
import com.mtdss.android.ipc.JVal
import com.mtdss.android.ipc.MtdssEvent
import com.mtdss.android.ipc.asLong
import com.mtdss.android.ipc.asString
import com.mtdss.android.ipc.opt
import com.mtdss.android.test.TestKit
import kotlinx.coroutines.CoroutineExceptionHandler
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableSharedFlow
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.File
import java.io.FileInputStream
import java.io.FileOutputStream
import java.io.InputStream
import java.util.concurrent.CopyOnWriteArrayList
import java.util.concurrent.Executor

/**
 * 同步写回执行端取消收口 + 位图臂去 echo(V4-2m iOS 小轮 A F1/F4 孪生对齐;
 * iOS SyncToSystemTests 取消收口两用例同象):写板效果缝注入(iOS 同构,
 * 缺省 = ClipboardWriter 平台面),伪 daemon 慢回铸「IPC 已回/在飞、
 * latest-wins 败者已被顶替取消」窗——
 * - 文字臂:败者零副作用(不写板/不记档/不挂 echo),赢家重跑全文入板
 *   (gate 未被败者毒化:shouldSkip 不误跳)+ echo 挂上(文字臂 echo 保留,
 *   spec §3);
 * - 位图臂:败者零伪降级 toast,赢家入板且**不挂 echo**(echo 域
 *   sha256(text) 文字专属,图像 id 死键不入 32 帽环)。
 *
 * toast 无观察缝(iOS toast 态 = Observable 属性;android 系统面)——「零伪
 * toast」以错误槽零记录代理:伪 toast 会走 withContext(Dispatchers.Main)
 * (JVM 单测无 Main dispatcher,误触即抛),scope 外泄异常全落 [leaked],
 * 恒空断言 = 败者零副作用全收口。
 */
class SyncWriteBackTest {

    /** scope 外泄异常槽(CoroutineExceptionHandler 收口;恒空断言用)。 */
    private val leaked = CopyOnWriteArrayList<Throwable>()

    /** 受测 scope(注入缝;错误槽兜未捕获面)。 */
    private val scope = CoroutineScope(
        SupervisorJob() + Dispatchers.IO +
            CoroutineExceptionHandler { _, e -> leaked.add(e) },
    )

    /** 事件流(构造即订阅面;用例直调 onClipboardChanged 不经事件路径)。 */
    private val events = MutableSharedFlow<MtdssEvent.ClipboardChanged>()

    /** Context 桩(效果缝注入后 context 只被缺省缝引用;用例不经手)。 */
    private fun stubContext(): Context = StubContext()

    /** 请求方法名提取(伪 daemon 路由用)。 */
    private fun methodOf(line: ByteArray): String =
        JVal.parse(String(line, Charsets.UTF_8)).opt("method")!!.asString()

    /** 应答帧(id 回填;result JSON 原样内嵌)。 */
    private fun answer(conn: FakeDaemon.ServerSide, line: ByteArray, result: String) {
        val id = JVal.parse(String(line, Charsets.UTF_8)).opt("id")!!.asLong()
        conn.sendLine("""{"id":$id,"result":$result}""")
    }

    @Test
    fun `文字臂取消收口——败者零副作用 赢家全文入板`() = TestKit.runTest {
        val entryId = "a".repeat(64)
        CaptureGate.clearEchoes() // echo 表全局静态,用例间隔离
        val fake = FakeDaemon()
        fake.onLine = { conn, line ->
            when (methodOf(line)) {
                "clipboard.list" -> answer(
                    conn, line,
                    """{"entries":[{"chars":5005,"files":[],"id":"$entryId","kind":"text",""" +
                        """"last_copied_ms":1,"last_device":"d","origin_device":"d",""" +
                        """"text":"预览帽内样本","text_truncated":true,"thumbs_n":0,"total_size":5013}],"total":1}""",
                )
                "clipboard.get" -> {
                    Thread.sleep(300) // 全文慢回:取消落在在飞窗口
                    answer(conn, line, """{"text":"全文完整内容"}""")
                }
                else -> answer(conn, line, """{"enabled":true}""") // clipboard.sync_get
            }
        }
        val client = IpcClient(fake, CoroutineScope(SupervisorJob()), backoff = { 25L })
        try {
            val written = CopyOnWriteArrayList<String>()
            val back = SyncWriteBack(
                context = stubContext(),
                ipc = { client },
                loggedIn = { true },
                foreground = { true },
                scope = scope,
                events = events,
                writeText = { text -> written.add(text); true },
                writeImage = { true },
            )
            back.onSyncSetApplied(enabled = true) // 开关缓存就位(免 clipSyncGet 等待)

            // 败者:clipList 已回、clipGet 在飞;胜者顶替(latest-wins 取消败者)
            back.onClipboardChanged()
            TestKit.awaitUntil {
                fake.connections.isNotEmpty() &&
                    fake.connections.first().received.any { methodOf(it) == "clipboard.get" }
            }
            back.onClipboardChanged()

            // 赢家:全文入板(败者若已毒 gate,shouldSkip 误跳 = written 恒空)
            TestKit.awaitUntil { written.isNotEmpty() }
            TestKit.awaitUntil { CaptureGate.echoIds().contains(entryId) }
            assertEquals("全文入板非截断预览", listOf("全文完整内容"), written.toList())
            assertTrue("败者零副作用(无写板/无记档外泄)", leaked.isEmpty())
        } finally {
            client.close()
            scope.cancel()
        }
    }

    @Test
    fun `位图臂取消收口——败者零伪toast 赢家入板且不挂echo`() = TestKit.runTest {
        val entryId = "b".repeat(64)
        CaptureGate.clearEchoes()
        val fake = FakeDaemon()
        fake.onLine = { conn, line ->
            when (methodOf(line)) {
                "clipboard.list" -> answer(
                    conn, line,
                    """{"entries":[{"chars":0,"files":[],"id":"$entryId","kind":"image",""" +
                        """"last_copied_ms":2,"last_device":"d","origin_device":"d","text":"",""" +
                        """"thumbs_n":1,"total_size":4}],"total":1}""",
                )
                "clipboard.thumb" -> {
                    Thread.sleep(300) // 取消窗同文字臂
                    answer(conn, line, """{"jpeg_b64":"AQI="}""")
                }
                else -> answer(conn, line, """{"enabled":true}""") // clipboard.sync_get
            }
        }
        val client = IpcClient(fake, CoroutineScope(SupervisorJob()), backoff = { 25L })
        try {
            val images = CopyOnWriteArrayList<ByteArray>()
            val back = SyncWriteBack(
                context = stubContext(),
                ipc = { client },
                loggedIn = { true },
                foreground = { true },
                scope = scope,
                events = events,
                writeText = { true },
                writeImage = { bytes -> images.add(bytes); true },
            )
            back.onSyncSetApplied(enabled = true)

            back.onClipboardChanged() // 败者:clipThumb 在飞
            TestKit.awaitUntil {
                fake.connections.isNotEmpty() &&
                    fake.connections.first().received.any { methodOf(it) == "clipboard.thumb" }
            }
            back.onClipboardChanged() // 胜者顶替

            TestKit.awaitUntil { images.isNotEmpty() } // 赢家入板(gate 未毒化)
            delay(100) // 记档同协程紧随写板;小窗让毕再断「不挂 echo」负向
            // 恒单张钉面(终审修,镜像 iOS XCTAssertEqual(images, [Data(...)]):
            // 败者取消/顶替不得重复入板,赢家字节原样;ByteArray 无内容等价,
            // 逐元素转 List<Byte> 再比)。
            assertEquals(
                "赢家 jpeg 原样入板且恒单张",
                listOf(byteArrayOf(0x01, 0x02).toList()),
                images.map { it.toList() },
            )
            assertFalse(
                "图像臂不挂 echo(echo 域 sha256(text) 文字专属,F4)",
                CaptureGate.echoIds().contains(entryId),
            )
            assertTrue("败者零伪降级 toast(Main 误触即落错误槽)", leaked.isEmpty())
        } finally {
            client.close()
            scope.cancel()
        }
    }

    // ── R3#2:按事件 ids 决策 + 前台回归补发防重(toast 效果缝注入记录面)──

    /** 文件条目 get 臂全量 JSON(id 注入;kind=files,text 整键缺省)。 */
    private fun filesEntryJson(id: String): String =
        """{"chars":0,"files":[{"is_dir":false,"name":"报告.pdf",""" +
            """"path":"C:\\报告.pdf","size":4096}],"id":"$id","kind":"files",""" +
            """"last_copied_ms":5,"last_device":"pc","origin_device":"pc",""" +
            """"thumbs_n":1,"total_size":4096}"""

    /** 文字条目 list 臂 JSON(id 注入;更晚 last_copied_ms = 顶位新条目)。 */
    private fun textListJson(id: String): String =
        """{"entries":[{"chars":3,"files":[],"id":"$id","kind":"text",""" +
            """"last_copied_ms":9,"last_device":"pc2","origin_device":"pc2",""" +
            """"text":"新条目","thumbs_n":0,"total_size":0}],"total":1}"""

    @Test
    fun `ids 决策——事件 ids 首个直取条目,顶位新条目不吞文件 toast`() = TestKit.runTest {
        val fileId = "f".repeat(64)
        CaptureGate.clearEchoes()
        val fake = FakeDaemon()
        fake.onLine = { conn, line ->
            when (methodOf(line)) {
                // get 臂直取目标 = 文件条目(事件 ids 指名的 PC 复制件)
                "clipboard.get" -> answer(conn, line, filesEntryJson(fileId))
                // current 首条 = 更晚的文字条目(拉取窗口内顶位——旧行为的
                // 决策源,会吞掉文件 toast 的元凶)
                "clipboard.list" -> answer(conn, line, textListJson("c".repeat(64)))
                else -> answer(conn, line, """{"enabled":true}""") // clipboard.sync_get
            }
        }
        val client = IpcClient(fake, CoroutineScope(SupervisorJob()), backoff = { 25L })
        try {
            val written = CopyOnWriteArrayList<String>()
            val toasts = CopyOnWriteArrayList<String>()
            val back = SyncWriteBack(
                context = stubContext(),
                ipc = { client },
                loggedIn = { true },
                foreground = { true },
                scope = scope,
                events = events,
                writeText = { text -> written.add(text); true },
                writeImage = { true },
                showToast = { toasts.add(it) },
            )
            back.onSyncSetApplied(enabled = true)

            back.onClipboardChanged(fileId) // 事件路径:ids 首个直取
            TestKit.awaitUntil { toasts.isNotEmpty() }

            assertEquals(listOf(SyncToSystem.TOAST_FILES), toasts.toList())
            assertTrue("顶位文字条目不被误写(旧 current[0] 决策面的反钉)", written.isEmpty())
            assertTrue(
                "ids 在场不经 current 首条(直取 clipboard.get)",
                fake.connections.first().received.none { methodOf(it) == "clipboard.list" },
            )
            assertTrue(leaked.isEmpty())
        } finally {
            client.close()
            scope.cancel()
        }
    }

    @Test
    fun `回归补发防重——同条不重弹,事件路径不受限`() = TestKit.runTest {
        val fileId = "f".repeat(64)
        CaptureGate.clearEchoes()
        val fake = FakeDaemon()
        fake.onLine = { conn, line ->
            when (methodOf(line)) {
                "clipboard.get" -> answer(conn, line, filesEntryJson(fileId))
                // current 首条 = 同一文件条目(回归补发走 current 兜底)
                "clipboard.list" -> answer(
                    conn, line,
                    """{"entries":[${filesEntryJson(fileId)}],"total":1}""",
                )
                else -> answer(conn, line, """{"enabled":true}""") // clipboard.sync_get
            }
        }
        val client = IpcClient(fake, CoroutineScope(SupervisorJob()), backoff = { 25L })
        try {
            val toasts = CopyOnWriteArrayList<String>()
            val back = SyncWriteBack(
                context = stubContext(),
                ipc = { client },
                loggedIn = { true },
                foreground = { true },
                scope = scope,
                events = events,
                writeText = { true },
                writeImage = { true },
                showToast = { toasts.add(it) },
            )
            back.onSyncSetApplied(enabled = true)

            // 事件路径:首次提示(记档 lastToastId)
            back.onClipboardChanged(fileId)
            TestKit.awaitUntil { toasts.isNotEmpty() }
            assertEquals(listOf(SyncToSystem.TOAST_FILES), toasts.toList())
            toasts.clear()

            // 回归补发:同条防重不弹(否则每次切回 App 都弹,烦人)
            back.onForegroundReturn()
            TestKit.awaitUntil {
                fake.connections.first().received.count { methodOf(it) == "clipboard.list" } >= 1
            }
            delay(200) // 拉取-决策-副作用链收尾窗
            assertTrue("回归补发同条已提示,不重弹", toasts.isEmpty())

            // 事件路径不受防重限制(前台新事件恒提示)
            back.onClipboardChanged(fileId)
            TestKit.awaitUntil { toasts.isNotEmpty() }
            assertEquals(listOf(SyncToSystem.TOAST_FILES), toasts.toList())
            assertTrue(leaked.isEmpty())
        } finally {
            client.close()
            scope.cancel()
        }
    }

    @Test
    fun `ids 取败退回 current 首条兜底`() = TestKit.runTest {
        val textId = "c".repeat(64)
        CaptureGate.clearEchoes()
        val fake = FakeDaemon()
        fake.onLine = { conn, line ->
            when (methodOf(line)) {
                // get 臂业务错(条目已折叠/清除)→ 直取失败
                "clipboard.get" -> {
                    val id = JVal.parse(String(line, Charsets.UTF_8)).opt("id")!!.asLong()
                    conn.sendLine("""{"id":$id,"error":{"code":-32001,"message":"条目不存在"}}""")
                }
                "clipboard.list" -> answer(conn, line, textListJson(textId))
                else -> answer(conn, line, """{"enabled":true}""") // clipboard.sync_get
            }
        }
        val client = IpcClient(fake, CoroutineScope(SupervisorJob()), backoff = { 25L })
        try {
            val written = CopyOnWriteArrayList<String>()
            val back = SyncWriteBack(
                context = stubContext(),
                ipc = { client },
                loggedIn = { true },
                foreground = { true },
                scope = scope,
                events = events,
                writeText = { text -> written.add(text); true },
                writeImage = { true },
                showToast = { },
            )
            back.onSyncSetApplied(enabled = true)

            back.onClipboardChanged("9".repeat(64)) // 目标条目已不在册
            TestKit.awaitUntil { written.isNotEmpty() }
            assertEquals("取败退回 current 首条(旧行为兼容)", listOf("新条目"), written.toList())
            assertTrue(leaked.isEmpty())
        } finally {
            client.close()
            scope.cancel()
        }
    }
}

/**
 * Context 全桩(android.jar 自 API 28 摘除 android.test.mock.MockContext;
 * 本测试的 context 仅被 SyncWriteBack 缺省写板缝引用,用例恒注入效果缝,
 * 桩成员全部缺省值永不被消费;签名逐项对照 compileSdk 37 stub)。
 */
@Suppress("DEPRECATION", "unused")
private class StubContext : Context() {

    override fun getAssets(): AssetManager? = null
    override fun getResources(): Resources? = null
    override fun getPackageManager(): PackageManager? = null
    override fun getContentResolver(): ContentResolver? = null
    override fun getMainLooper(): Looper? = null
    override fun getApplicationContext(): Context? = null
    override fun getApplicationInfo(): ApplicationInfo? = null
    override fun getClassLoader(): ClassLoader? = null
    override fun getPackageName(): String = ""
    override fun getPackageCodePath(): String? = null
    override fun getPackageResourcePath(): String? = null

    override fun getDataDir(): File? = null
    override fun getFilesDir(): File? = null
    override fun getCacheDir(): File? = null
    override fun getCodeCacheDir(): File? = null
    override fun getNoBackupFilesDir(): File? = null
    override fun getExternalCacheDir(): File? = null
    override fun getExternalFilesDir(type: String?): File? = null
    override fun getDir(name: String?, mode: Int): File? = null
    override fun getDatabasePath(name: String?): File? = null
    override fun getFileStreamPath(name: String?): File? = null
    override fun getSharedPreferences(name: String?, mode: Int): SharedPreferences? = null
    override fun getObbDir(): File? = null

    override fun getExternalCacheDirs(): Array<File> = arrayOf()
    override fun getExternalFilesDirs(type: String?): Array<File> = arrayOf()
    override fun getObbDirs(): Array<File> = arrayOf()
    override fun getExternalMediaDirs(): Array<File> = arrayOf()
    override fun fileList(): Array<String> = arrayOf()
    override fun databaseList(): Array<String> = arrayOf()

    override fun moveSharedPreferencesFrom(sourceContext: Context?, name: String?): Boolean = false
    override fun deleteSharedPreferences(name: String?): Boolean = false
    override fun deleteFile(name: String?): Boolean = false
    override fun deleteDatabase(name: String?): Boolean = false
    override fun moveDatabaseFrom(sourceContext: Context?, name: String?): Boolean = false
    override fun isDeviceProtectedStorage(): Boolean = false

    override fun openFileInput(name: String?): FileInputStream? = null
    override fun openFileOutput(name: String?, mode: Int): FileOutputStream? = null

    override fun openOrCreateDatabase(
        name: String?,
        mode: Int,
        factory: android.database.sqlite.SQLiteDatabase.CursorFactory?,
    ): android.database.sqlite.SQLiteDatabase? = null

    override fun openOrCreateDatabase(
        name: String?,
        mode: Int,
        factory: android.database.sqlite.SQLiteDatabase.CursorFactory?,
        errorHandler: DatabaseErrorHandler?,
    ): android.database.sqlite.SQLiteDatabase? = null

    override fun getSystemService(name: String): Any? = null
    override fun getSystemServiceName(serviceClass: Class<*>): String? = null
    override fun getTheme(): Resources.Theme? = null
    override fun setTheme(resId: Int) = Unit

    override fun startActivity(intent: Intent) = Unit
    override fun startActivity(intent: Intent, options: Bundle?) = Unit
    override fun startActivities(intents: Array<Intent>) = Unit
    override fun startActivities(intents: Array<Intent>, options: Bundle?) = Unit
    override fun startIntentSender(
        intent: IntentSender?,
        fillInIntent: Intent?,
        flagsMask: Int,
        flagsValues: Int,
        extraFlags: Int,
    ) = Unit
    override fun startIntentSender(
        intent: IntentSender?,
        fillInIntent: Intent?,
        flagsMask: Int,
        flagsValues: Int,
        extraFlags: Int,
        options: Bundle?,
    ) = Unit
    override fun startInstrumentation(
        className: ComponentName,
        profileFile: String?,
        arguments: Bundle?,
    ): Boolean = false

    override fun startService(service: Intent): ComponentName? = null
    override fun startForegroundService(service: Intent): ComponentName? = null
    override fun stopService(service: Intent): Boolean = false

    override fun bindService(service: Intent, conn: ServiceConnection, flags: Int): Boolean = false
    override fun bindService(
        service: Intent,
        flags: Int,
        executor: Executor,
        conn: ServiceConnection,
    ): Boolean = false
    override fun unbindService(conn: ServiceConnection) = Unit

    override fun sendBroadcast(intent: Intent) = Unit
    override fun sendBroadcast(intent: Intent, receiverPermission: String?) = Unit
    override fun sendBroadcastAsUser(intent: Intent, user: UserHandle) = Unit
    override fun sendBroadcastAsUser(intent: Intent, user: UserHandle, receiverPermission: String?) = Unit
    override fun sendOrderedBroadcast(intent: Intent, receiverPermission: String?) = Unit
    override fun sendOrderedBroadcast(
        intent: Intent,
        receiverPermission: String?,
        resultReceiver: BroadcastReceiver?,
        scheduler: Handler?,
        initialCode: Int,
        initialData: String?,
        initialExtras: Bundle?,
    ) = Unit
    override fun sendOrderedBroadcastAsUser(
        intent: Intent,
        user: UserHandle,
        receiverPermission: String?,
        resultReceiver: BroadcastReceiver?,
        scheduler: Handler?,
        initialCode: Int,
        initialData: String?,
        initialExtras: Bundle?,
    ) = Unit
    override fun sendStickyBroadcast(intent: Intent) = Unit
    override fun sendStickyOrderedBroadcast(
        intent: Intent,
        resultReceiver: BroadcastReceiver?,
        scheduler: Handler?,
        initialCode: Int,
        initialData: String?,
        initialExtras: Bundle?,
    ) = Unit
    override fun sendStickyBroadcastAsUser(intent: Intent, user: UserHandle) = Unit
    override fun sendStickyOrderedBroadcastAsUser(
        intent: Intent,
        user: UserHandle,
        resultReceiver: BroadcastReceiver?,
        scheduler: Handler?,
        initialCode: Int,
        initialData: String?,
        initialExtras: Bundle?,
    ) = Unit
    override fun removeStickyBroadcast(intent: Intent) = Unit
    override fun removeStickyBroadcastAsUser(intent: Intent, user: UserHandle) = Unit

    override fun registerReceiver(receiver: BroadcastReceiver?, filter: IntentFilter): Intent? = null
    override fun registerReceiver(receiver: BroadcastReceiver?, filter: IntentFilter, flags: Int): Intent? = null
    override fun registerReceiver(
        receiver: BroadcastReceiver?,
        filter: IntentFilter,
        broadcastPermission: String?,
        scheduler: Handler?,
    ): Intent? = null
    override fun registerReceiver(
        receiver: BroadcastReceiver?,
        filter: IntentFilter,
        broadcastPermission: String?,
        scheduler: Handler?,
        flags: Int,
    ): Intent? = null
    override fun unregisterReceiver(receiver: BroadcastReceiver) = Unit

    override fun checkPermission(permission: String, pid: Int, uid: Int): Int = 0
    override fun checkCallingPermission(permission: String): Int = 0
    override fun checkCallingOrSelfPermission(permission: String): Int = 0
    override fun checkSelfPermission(permission: String): Int = 0
    override fun checkUriPermission(uri: Uri?, pid: Int, uid: Int, modeFlags: Int): Int = 0
    override fun checkUriPermission(
        uri: Uri?,
        readPermission: String?,
        writePermission: String?,
        pid: Int,
        uid: Int,
        modeFlags: Int,
    ): Int = 0
    override fun checkCallingUriPermission(uri: Uri?, modeFlags: Int): Int = 0
    override fun checkCallingOrSelfUriPermission(uri: Uri?, modeFlags: Int): Int = 0

    override fun enforcePermission(permission: String, pid: Int, uid: Int, message: String?) = Unit
    override fun enforceCallingPermission(permission: String, message: String?) = Unit
    override fun enforceCallingOrSelfPermission(permission: String, message: String?) = Unit
    override fun enforceUriPermission(
        uri: Uri?,
        pid: Int,
        uid: Int,
        modeFlags: Int,
        message: String?,
    ) = Unit
    override fun enforceUriPermission(
        uri: Uri?,
        readPermission: String?,
        writePermission: String?,
        pid: Int,
        uid: Int,
        modeFlags: Int,
        message: String?,
    ) = Unit
    override fun enforceCallingUriPermission(uri: Uri?, modeFlags: Int, message: String?) = Unit
    override fun enforceCallingOrSelfUriPermission(uri: Uri?, modeFlags: Int, message: String?) = Unit

    override fun grantUriPermission(targetPackage: String?, uri: Uri?, modeFlags: Int) = Unit
    override fun revokeUriPermission(uri: Uri?, modeFlags: Int) = Unit
    override fun revokeUriPermission(targetPackage: String?, uri: Uri?, modeFlags: Int) = Unit

    override fun createPackageContext(packageName: String?, flags: Int): Context? = null
    override fun createContextForSplit(splitName: String?): Context? = null
    override fun createConfigurationContext(overrideConfiguration: Configuration): Context? = null
    override fun createDisplayContext(display: Display): Context? = null
    override fun createDeviceProtectedStorageContext(): Context? = null

    override fun getWallpaper(): Drawable? = null
    override fun setWallpaper(bitmap: Bitmap?) = Unit
    override fun setWallpaper(inputStream: InputStream?) = Unit
    override fun peekWallpaper(): Drawable? = null
    override fun getWallpaperDesiredMinimumWidth(): Int = 0
    override fun getWallpaperDesiredMinimumHeight(): Int = 0
    override fun clearWallpaper() = Unit
}
