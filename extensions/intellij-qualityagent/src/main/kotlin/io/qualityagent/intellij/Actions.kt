package io.qualityagent.intellij

import com.intellij.notification.NotificationType
import com.intellij.openapi.actionSystem.AnAction
import com.intellij.openapi.actionSystem.AnActionEvent
import com.intellij.openapi.progress.ProgressIndicator
import com.intellij.openapi.progress.ProgressManager
import com.intellij.openapi.progress.Task
import com.intellij.openapi.project.Project
import com.intellij.openapi.ui.Messages

/** Core çağrısını arka planda, ilerleme göstergesiyle çalıştırır. */
fun background(project: Project, title: String, work: (ProgressIndicator) -> String?) {
    ProgressManager.getInstance().run(object : Task.Backgroundable(project, title, true) {
        override fun run(indicator: ProgressIndicator) {
            try {
                if (!QualityAgent.client.ensureDaemon()) error("QualityAgent daemon is not running (run `qualityagent doctor`)")
                work(indicator)?.let { QualityAgent.notify(project, it) }
            } catch (e: Exception) {
                QualityAgent.notify(project, "QualityAgent: ${e.message}", NotificationType.ERROR)
            }
            QualityAgentToolWindowFactory.refreshAll(project)
        }
    })
}

class StartSessionAction : AnAction() {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        val root = QualityAgent.root(project) ?: return
        val adapters = arrayOf("claude-code", "copilot-vscode", "llm-gateway", "ide-manual")
        val i = Messages.showChooseDialog(project, "Which agent will write the code?", "Start Quality Session", null, adapters, adapters[0])
        if (i < 0) return
        val isolation = if (adapters[i] == "claude-code") "worktree" else "snapshot-revert"
        background(project, "Starting quality session") {
            val v = QualityAgent.client.create(root, adapters[i], isolation)
            val s = v.getAsJsonObject("session")
            "Session ${s.str("id")}: ${v.getAsJsonObject("mode").str("effective")} mode. Candidate: ${s.str("candidateRoot")}"
        }
    }
}

class RunManagedAction : AnAction() {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        val root = QualityAgent.root(project) ?: return
        val prompt = Messages.showMultilineInputDialog(project, "Task for the QualityAgent agent (isolated worktree, Strict mode)", "Run Managed Agent", "", null, null)
            ?.takeIf { it.isNotBlank() } ?: return
        background(project, "QualityAgent agent working") { ind ->
            val v = QualityAgent.client.runManaged(root, prompt)
            val id = v.getAsJsonObject("session").str("id")
            while (true) {
                ind.checkCanceled()
                Thread.sleep(1500)
                val r = QualityAgent.client.run(id)
                if (r["running"].asBoolean) continue
                r["error"]?.let { return@background "Agent failed: ${it.asString}" }
                val rep = r.getAsJsonObject("report")
                return@background "${rep.str("state")}: ${rep.str("finalMessage").take(400)}"
            }
            @Suppress("UNREACHABLE_CODE") null
        }
    }
}

abstract class SessionAction(private val title: String) : AnAction() {
    abstract fun perform(id: String): String

    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        background(project, title) {
            val s = QualityAgent.current(project) ?: return@background "No QualityAgent session for this project."
            perform(s.str("id"))
        }
    }
}

class ValidateAction : SessionAction("Running quality gate") {
    override fun perform(id: String): String {
        val r = QualityAgent.client.validate(id)
        val d = r.getAsJsonObject("directive")
        val outcome = r["decision"]?.takeIf { it.isJsonObject }?.asJsonObject?.str("outcome") ?: ""
        return "Gate $outcome: ${d.str("message").ifEmpty { d.str("reason") }.take(500)}"
    }
}

class PromoteAction : SessionAction("Promoting verified changes") {
    override fun perform(id: String): String {
        val r = QualityAgent.client.promote(id)
        return "Promoted ${r.getAsJsonArray("files").size()} file(s)."
    }
}

class CancelAction : SessionAction("Cancelling session") {
    override fun perform(id: String): String {
        QualityAgent.client.cancel(id)
        return "Session cancelled; unverified changes were not promoted."
    }
}

/** Provider kurulumu: Sonar token'ı OS kimlik deposuna yazılır (CLI'ya stdin'den verilir). */
class SetSonarTokenAction : AnAction() {
    override fun actionPerformed(e: AnActionEvent) {
        val project = e.project ?: return
        val token = Messages.showPasswordDialog(
            project, "SonarQube Server/Cloud user token (stored in the OS credential store as SONARQUBE_TOKEN)",
            "QualityAgent: Sonar Token", null,
        )?.trim() ?: return
        if (token.isEmpty() || token.any { it.isWhitespace() || it == '"' || it == '\\' }) {
            Messages.showErrorDialog(project, "Token must not be empty or contain spaces, quotes or backslashes.", "QualityAgent")
            return
        }
        // Daemon gerekmez: CLI doğrudan OS kimlik deposuna yazar.
        com.intellij.openapi.application.ApplicationManager.getApplication().executeOnPooledThread {
            try {
                val p = ProcessBuilder("qualityagent", "secret", "set", "SONARQUBE_TOKEN").redirectErrorStream(true).start()
                p.outputStream.use { it.write((token + "\n").toByteArray()) }
                val out = p.inputStream.bufferedReader().readText().trim()
                if (p.waitFor() != 0) error(out)
                QualityAgent.notify(project, "QualityAgent: Sonar token stored in the OS credential store.")
            } catch (ex: Exception) {
                QualityAgent.notify(project, "QualityAgent: could not store the token: ${ex.message}", NotificationType.ERROR)
            }
        }
    }
}
