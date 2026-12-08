package io.qualityagent.intellij

import com.google.gson.JsonObject
import com.intellij.notification.NotificationGroupManager
import com.intellij.notification.NotificationType
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.fileEditor.FileDocumentManager
import com.intellij.openapi.project.Project
import java.io.File

/** Proje başına küçük yardımcılar: ilgili oturumlar, bildirimler, dirty buffer raporu. */
object QualityAgent {
    val client = CoreClient()

    fun root(project: Project): String? = project.basePath?.let { File(it).canonicalPath }

    fun sessions(project: Project): List<JsonObject> {
        val r = root(project) ?: return emptyList()
        return try {
            client.sessions().filter { s ->
                val repo = s.str("repoRoot"); val cand = s.str("candidateRoot")
                r == repo || r == cand || r.startsWith("$repo/")
            }
        } catch (_: Exception) {
            emptyList()
        }
    }

    private val terminal = setOf("PROMOTED", "BLOCKED", "NEEDS_APPROVAL", "FAILED", "CANCELLED", "INTERRUPTED", "CONFLICTED")

    fun current(project: Project): JsonObject? {
        val l = sessions(project)
        return l.firstOrNull { it.str("state") !in terminal } ?: l.firstOrNull()
    }

    fun notify(project: Project?, text: String, type: NotificationType = NotificationType.INFORMATION) {
        NotificationGroupManager.getInstance().getNotificationGroup("QualityAgent").createNotification(text, type).notify(project)
    }

    /** Kaydedilmemiş dosyaları Core'a bildirir (dirty buffer → gate UNKNOWN). */
    fun reportDirty(project: Project) {
        val s = current(project) ?: return
        if (s.str("state") in terminal) return
        val cand = s.str("candidateRoot")
        val dirty = ApplicationManager.getApplication().runReadAction<List<String>> {
            FileDocumentManager.getInstance().unsavedDocuments.mapNotNull { FileDocumentManager.getInstance().getFile(it)?.path }
                .filter { it.startsWith("$cand/") }.map { it.removePrefix("$cand/") }.sorted()
        }
        try {
            client.event(s.str("id"), "candidate.file-changed", mapOf("dirty" to dirty))
        } catch (_: Exception) {
        }
    }

    fun describe(v: JsonObject): String {
        val s = v.getAsJsonObject("session")
        val mode = v.getAsJsonObject("mode")
        val sb = StringBuilder()
        sb.appendLine("session   ${s.str("id")}")
        sb.appendLine("state     ${s.str("state")}")
        sb.appendLine("adapter   ${s.getAsJsonObject("agent").str("adapter")}")
        sb.appendLine("mode      ${mode.str("effective")} (requested ${mode.str("requested")})")
        sb.appendLine("isolation ${s.str("isolation")}")
        sb.appendLine("candidate ${s.str("candidateRoot")}")
        sb.appendLine("repairs   ${s["repairCount"]}/${s["maxRepairLoops"]}")
        val d = v["latestDecision"]
        if (d != null && d.isJsonObject) {
            sb.appendLine("gate      ${d.asJsonObject.str("outcome")}")
            for (f in d.asJsonObject.getAsJsonArray("blockingFindings")) {
                val o = f.asJsonObject
                val loc = o.getAsJsonObject("location")
                sb.appendLine("  - ${loc.str("path")}:${loc["startLine"] ?: 0} ${o.str("message")} [${o.getAsJsonObject("source").str("ruleId")}]")
            }
        }
        v["candidatePatch"]?.takeIf { !it.isJsonNull }?.let { sb.appendLine("patch     ${it.asString}") }
        return sb.toString()
    }
}
