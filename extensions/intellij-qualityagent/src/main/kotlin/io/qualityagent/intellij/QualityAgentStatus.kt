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
    }
}
