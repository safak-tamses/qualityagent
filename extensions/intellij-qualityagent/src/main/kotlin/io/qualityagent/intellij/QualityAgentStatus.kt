package io.qualityagent.intellij

import com.intellij.openapi.application.ReadAction
import com.intellij.openapi.fileEditor.FileDocumentManager
import com.intellij.openapi.project.Project
import com.intellij.openapi.util.Disposer
import com.intellij.openapi.vfs.LocalFileSystem
import com.intellij.openapi.startup.ProjectActivity
import com.intellij.openapi.wm.StatusBar
import com.intellij.openapi.wm.StatusBarWidget
import com.intellij.openapi.wm.StatusBarWidgetFactory
import com.intellij.util.concurrency.AppExecutorUtil
import java.util.concurrent.ScheduledFuture
import java.util.concurrent.TimeUnit

class QualityAgentStatusFactory : StatusBarWidgetFactory {
    override fun getId() = "QualityAgentStatus"
    override fun getDisplayName() = "QualityAgent"
    override fun createWidget(project: Project): StatusBarWidget = QualityAgentStatusWidget(project)
}

class QualityAgentStatusWidget(private val project: Project) : StatusBarWidget, StatusBarWidget.TextPresentation {
    @Volatile private var text = "QA: …"
    private var bar: StatusBar? = null
    private var task: ScheduledFuture<*>? = null

    override fun ID() = "QualityAgentStatus"
    override fun getPresentation() = this
    override fun getText() = text
    override fun getTooltipText() = "QualityAgent quality gate"
    override fun getAlignment() = 0f

    override fun install(statusBar: StatusBar) {
        bar = statusBar
        task = AppExecutorUtil.getAppScheduledExecutorService().scheduleWithFixedDelay({
            val s = QualityAgent.current(project)
            text = when {
                QualityAgent.client.runtime() == null -> "QA: offline"
                s == null -> "QA: idle"
                else -> "QA: ${s.str("state").lowercase()}" + (s["repairCount"]?.asInt?.takeIf { it > 0 }?.let { " $it/${s["maxRepairLoops"]}" } ?: "")
            }
            bar?.updateWidget(ID())
        }, 0, 3, TimeUnit.SECONDS)
    }

    override fun dispose() {
        task?.cancel(false)
    }
}

/** Proje açılınca daemon'u başlatır (ayar: QUALITYAGENT_NO_AUTOSTART). */
class QualityAgentStartup : ProjectActivity {
    override suspend fun execute(project: Project) {
        if (System.getenv("QUALITYAGENT_NO_AUTOSTART") == null) QualityAgent.client.ensureDaemon()
        // Core'un analiz için ihtiyaç duyduğu ama IDE'nin henüz tanımadığı dosyaları (yeni dosyalar,
        // candidate worktree) VFS'e yükler ve belgesini açar, böylece SonarQube for IDE onları indeksler.
        val base = project.basePath ?: return
        val task = AppExecutorUtil.getAppScheduledExecutorService().scheduleWithFixedDelay({
            val paths = try { QualityAgent.client.ideOpenRequests() } catch (_: Exception) { emptyList() }
            for (p in paths.filter { it.startsWith("$base/") }) {
                val vf = LocalFileSystem.getInstance().refreshAndFindFileByPath(p) ?: continue
                ReadAction.run<RuntimeException> { FileDocumentManager.getInstance().getDocument(vf) }
            }
        }, 1, 1, TimeUnit.SECONDS)
        Disposer.register(project) { task.cancel(false) }
        // SonarQube for IDE açık belgenin içeriğini analiz eder. Core analizden önce dosyanın disk hash'ini
        // yayınlar; bu proje kendi dosyaları için belgenin diskle aynı olup olmadığını bildirir.
        val client = "intellij-" + java.util.UUID.randomUUID()
        val sync = AppExecutorUtil.getAppScheduledExecutorService().scheduleWithFixedDelay({
            val reqs = try { QualityAgent.client.ideSync(client, listOf(base)) } catch (_: Exception) { return@scheduleWithFixedDelay }
            val acks = reqs.filter { it.path.startsWith("$base/") }.mapNotNull { r ->
                bufferInSync(r.path, r.sha256)?.let { mapOf("path" to r.path, "sha256" to r.sha256, "inSync" to it) }
            }
            if (acks.isNotEmpty()) try { QualityAgent.client.ideSyncAcks(acks) } catch (_: Exception) { }
        }, 1000, 250, TimeUnit.MILLISECONDS)
        Disposer.register(project) { sync.cancel(false) }
    }
}

/** Belge diskteki (verilen hash'li) içerikle aynı mı? `null`: dosya okunamadı ya da disk değişti. */
fun bufferInSync(path: String, sha256: String): Boolean? {
    val raw = try { java.io.File(path).readBytes() } catch (_: Exception) { return null }
    val hex = java.security.MessageDigest.getInstance("SHA-256").digest(raw).joinToString("") { "%02x".format(it) }
    if (hex != sha256) return null
    // Yeniden yüklemeyi tetikler (değişmemiş belgeler diskten yenilenir).
    val vf = LocalFileSystem.getInstance().refreshAndFindFileByPath(path) ?: return null
    return ReadAction.compute<Boolean, RuntimeException> {
        val fdm = FileDocumentManager.getInstance()
        val doc = fdm.getCachedDocument(vf) ?: return@compute true // açık belge yok: disk analiz edilir
        val disk = String(raw, Charsets.UTF_8).removePrefix("\uFEFF").replace("\r\n", "\n").replace('\r', '\n')
        !fdm.isDocumentUnsaved(doc) && doc.text == disk
    }
}
