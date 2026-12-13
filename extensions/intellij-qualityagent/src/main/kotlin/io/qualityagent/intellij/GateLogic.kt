package io.qualityagent.intellij

import com.google.gson.GsonBuilder
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.io.File
import java.net.URI

// Saf (IntelliJ API'sine bağımlı olmayan) yardımcılar; VS Code eklentisindeki `logic.ts` ile aynı
// davranışı uygular. Birim testleri `src/test/kotlin` altındadır.

/** Basit arayüzdeki üç seçenek. `id`, Core'un okuduğu `gate.json` değeridir. */
enum class AgentChoice(val id: String, val label: String, val detail: String) {
    COPILOT("copilot", "GitHub Copilot", "Copilot CLI (repository hooks)"),
    CLAUDE("claude", "Claude Code", "Claude Code plugin and claude CLI"),
    LOCAL_LLM("local-llm", "Local LLM", "Any OpenAI-compatible client (Continue, Cline…)");

    /** `qa-hook install` hedefleri (chat + CLI). Anahtar dosyası depo düzeyinde olduğundan
     *  VS Code ile aynı hedefler kurulur; aynı depo iki IDE'de de korunur. */
    val hookInstalls: List<String>
        get() = when (this) {
            COPILOT -> listOf("copilot", "copilot-cli")
            CLAUDE -> listOf("claude-code")
            LOCAL_LLM -> emptyList()
        }

    /** Core'daki adapter kimlikleri (oturum listesini süzmek için). */
    val adapters: List<String>
        get() = when (this) {
            COPILOT -> listOf("copilot-vscode", "copilot-cli")
            CLAUDE -> listOf("claude-code")
            LOCAL_LLM -> listOf("llm-gateway")
        }

    companion object {
        fun of(id: String?): AgentChoice? = entries.firstOrNull { it.id == id }
    }
}

/** Core'un okuduğu anahtar dosyası (bkz. `qa-ipc::gate_switch`). */
const val SWITCH_FILE = ".qualityagent/gate.json"

data class GateSwitch(val enabled: Boolean, val agent: AgentChoice?)

fun readSwitch(root: String): GateSwitch? = try {
    val o = JsonParser.parseString(File(root, SWITCH_FILE).readText()).asJsonObject
    val e = o["enabled"]
    if (e == null || !e.isJsonPrimitive || !e.asJsonPrimitive.isBoolean) null
    else GateSwitch(e.asBoolean, AgentChoice.of(o["agent"]?.takeIf { it.isJsonPrimitive }?.asString))
} catch (_: Exception) {
    null
}

fun writeSwitch(root: String, sw: GateSwitch) {
    val f = File(root, SWITCH_FILE)
    f.parentFile.mkdirs()
    val o = JsonObject().apply {
        addProperty("enabled", sw.enabled)
        sw.agent?.let { addProperty("agent", it.id) }
    }
    f.writeText(GsonBuilder().setPrettyPrinting().create().toJson(o) + "\n")
}

/** Gateway upstream'i için OpenAI-compatible taban URL'si (http/https). */
fun validLlmUrl(u: String?): Boolean = try {
    val s = URI(u?.trim() ?: "").scheme
    (s == "http" || s == "https") && URI(u!!.trim()).host != null
} catch (_: Exception) {
    false
}

const val LLM_KEY_ENV = "QUALITYAGENT_LLM_API_KEY"

/** Daemon'ın `serve` argümanları. Gateway yalnızca Local LLM açıkken başlatılır. */
fun serveArgs(agent: AgentChoice?, enabled: Boolean, llmUrl: String?, root: String?, llmKeySet: Boolean): List<String> {
    val args = mutableListOf("serve")
    if (enabled && agent == AgentChoice.LOCAL_LLM && validLlmUrl(llmUrl)) {
        args += listOf("--gateway-upstream", llmUrl!!.trim().trimEnd('/'))
        if (root != null) args += listOf("--gateway-workspace", root)
        if (llmKeySet) args += listOf("--gateway-key-env", LLM_KEY_ENV)
    }
    return args
}

fun wantsGateway(args: List<String>) = "--gateway-upstream" in args

// ---------------------------------------------------------------- doğrulayıcılar ve bulgular

private val VALIDATOR_LABELS = mapOf(
    "sonarqube-ide" to "SonarQube for IDE",
    "secrets" to "Secret detection",
    "sast" to "SAST (OpenGrep / Semgrep)",
    "sca" to "Dependencies (OSV-Scanner)",
    "pattern" to "Pattern rules",
)

fun validatorLabel(id: String) = VALIDATOR_LABELS[id] ?: id

/** Panelin "son 30 gün" satırı (`/v1/metrics`); henüz doğrulanmış tur yoksa `null`. VS Code ile aynı metin. */
fun metricsSummary(m: JsonObject?): String? {
    val turns = m?.get("verifiedTurns")?.asLong ?: return null
    if (turns == 0L) return null
    fun pct(x: Double) = "${Math.round(x * 100)}%"
    val failed = m["sessionsWithFail"]?.asLong ?: 0
    var s = "$turns checks · blocked ${pct(m["catchRate"]?.asDouble ?: 0.0)}"
    if (failed > 0) {
        val rounds = String.format(java.util.Locale.ROOT, "%.1f", m["avgRepairRounds"]?.asDouble ?: 0.0)
        s += " · fixed by the assistant ${pct(m["autoFixRate"]?.asDouble ?: 0.0)} (${m["autoFixedSessions"]?.asLong ?: 0}/$failed, avg $rounds rounds)"
    }
    val top = m.getAsJsonArray("topRules")?.firstOrNull()?.asJsonObject
    if (top != null) s += " · top rule ${top["rule"].asString} (${top["count"].asLong})"
    return s
}

data class FindingRow(val rule: String, val severity: String, val message: String, val where: String)
data class FindingGroup(val provider: String, val label: String, val total: Int, val findings: List<FindingRow>)

private val SEVERITY_RANK = mapOf("blocker" to 5, "critical" to 4, "major" to 3, "minor" to 2, "info" to 1)
private fun rank(s: String) = SEVERITY_RANK[s.lowercase()] ?: 0

/**
 * Engelleyen bulguları (Core'un `blockingFindings` JSON'u) provider'a göre gruplar. En ciddi
 * bulgusu en yüksek grup önce; grup içinde önem sırası; grup başına en fazla [perGroup] satır.
 */
fun groupFindings(findings: List<JsonObject>, perGroup: Int = 5): List<FindingGroup> =
    findings.groupBy { it.getAsJsonObject("source").str("provider") }
        .map { (provider, list) ->
            val sorted = list.sortedByDescending { rank(it.str("severity")) }
            val top = rank(sorted.first().str("severity"))
            top to FindingGroup(
                provider, validatorLabel(provider), list.size,
                sorted.take(perGroup).map { f ->
                    val loc = f.getAsJsonObject("location")
                    val line = loc["startLine"]?.takeIf { !it.isJsonNull }?.asInt
                    FindingRow(
                        f.getAsJsonObject("source").str("ruleId"), f.str("severity").uppercase(), f.str("message"),
                        loc.str("path") + (line?.let { ":$it" } ?: ""),
                    )
                },
            )
        }
        .sortedWith(compareByDescending<Pair<Int, FindingGroup>> { it.first }.thenBy { it.second.label })
        .map { it.second }
