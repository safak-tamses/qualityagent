package io.qualityagent.intellij

import com.google.gson.JsonObject
import com.intellij.openapi.actionSystem.ActionManager
import com.intellij.openapi.actionSystem.ActionPlaces
import com.intellij.openapi.actionSystem.DefaultActionGroup
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.project.DumbAware
import com.intellij.openapi.project.Project
import com.intellij.openapi.wm.ToolWindow
import com.intellij.openapi.wm.ToolWindowFactory
import com.intellij.ui.components.JBList
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.components.JBTextArea
import com.intellij.ui.content.ContentFactory
import com.intellij.util.concurrency.AppExecutorUtil
import java.awt.BorderLayout
import java.awt.Font
import java.util.concurrent.TimeUnit
import javax.swing.DefaultListModel
import javax.swing.JPanel
import javax.swing.JSplitPane

/** Oturum listesi + seçili oturumun kararı. 3 sn'de bir yenilenir. */
class QualityAgentToolWindowFactory : ToolWindowFactory, DumbAware {
    override fun createToolWindowContent(project: Project, toolWindow: ToolWindow) {
        val panel = SessionsPanel(project)
        toolWindow.contentManager.addContent(ContentFactory.getInstance().createContent(panel, "", false))
        panels[project] = panel
        val f = AppExecutorUtil.getAppScheduledExecutorService().scheduleWithFixedDelay({
            if (!project.isDisposed) {
                panel.reload()
                QualityAgent.reportDirty(project)
            }
        }, 0, 3, TimeUnit.SECONDS)
        toolWindow.disposable.let { com.intellij.openapi.util.Disposer.register(it) { f.cancel(false); panels.remove(project) } }
    }

    companion object {
        private val panels = java.util.concurrent.ConcurrentHashMap<Project, SessionsPanel>()
        fun refreshAll(project: Project) = panels[project]?.reload()
    }
}

class SessionsPanel(private val project: Project) : JPanel(BorderLayout()) {
    private val model = DefaultListModel<String>()
    private val list = JBList(model)
    private val details = JBTextArea().apply { isEditable = false; font = Font(Font.MONOSPACED, Font.PLAIN, 12) }
    private var ids: List<String> = emptyList()

    init {
        val group = DefaultActionGroup().apply {
            listOf("QualityAgent.StartSession", "QualityAgent.RunManaged", "QualityAgent.Validate", "QualityAgent.Promote", "QualityAgent.Cancel")
                .mapNotNull { ActionManager.getInstance().getAction(it) }.forEach(::add)
        }
        val toolbar = ActionManager.getInstance().createActionToolbar(ActionPlaces.TOOLWINDOW_CONTENT, group, true)
        toolbar.targetComponent = this
        add(toolbar.component, BorderLayout.NORTH)
        add(JSplitPane(JSplitPane.VERTICAL_SPLIT, JBScrollPane(list), JBScrollPane(details)).apply { resizeWeight = 0.35 }, BorderLayout.CENTER)
        list.addListSelectionListener { if (!it.valueIsAdjusting) showSelected() }
    }

    fun reload() {
        val sessions: List<JsonObject> = QualityAgent.sessions(project).take(20)
        val rows = sessions.map { s ->
            "${s.str("state").padEnd(12)} ${s.getAsJsonObject("agent").str("adapter").padEnd(15)} ${s.str("enforcement")}  ${s.str("id").takeLast(8)}"
        }
        ApplicationManager.getApplication().invokeLater {
            val sel = list.selectedIndex.takeIf { it >= 0 }?.let { ids.getOrNull(it) }
            ids = sessions.map { it.str("id") }
            if (rows != model.elements().toList()) {
                model.clear(); rows.forEach(model::addElement)
            }
            val idx = sel?.let { ids.indexOf(it) } ?: if (ids.isNotEmpty()) 0 else -1
            if (idx >= 0 && list.selectedIndex != idx) list.selectedIndex = idx
            if (ids.isEmpty()) details.text = if (QualityAgent.client.runtime() == null) "QualityAgent daemon is offline." else "No quality session for this project."
            else showSelected()
        }
    }

    private fun showSelected() {
        val id = ids.getOrNull(list.selectedIndex) ?: return
        AppExecutorUtil.getAppExecutorService().execute {
            val text = try { QualityAgent.describe(QualityAgent.client.session(id)) } catch (e: Exception) { "error: ${e.message}" }
            ApplicationManager.getApplication().invokeLater { if (details.text != text) details.text = text }
        }
    }
}
