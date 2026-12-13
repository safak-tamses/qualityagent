package io.qualityagent.intellij

import com.intellij.credentialStore.CredentialAttributes
import com.intellij.credentialStore.Credentials
import com.intellij.credentialStore.generateServiceName
import com.intellij.ide.passwordSafe.PasswordSafe
import com.intellij.ide.util.PropertiesComponent
import com.intellij.openapi.application.ApplicationManager
import com.intellij.openapi.ide.CopyPasteManager
import com.intellij.openapi.project.Project
import com.intellij.ui.JBColor
import com.intellij.ui.components.JBCheckBox
import com.intellij.ui.components.JBLabel
import com.intellij.ui.components.JBPasswordField
import com.intellij.ui.components.JBRadioButton
import com.intellij.ui.components.JBScrollPane
import com.intellij.ui.components.JBTextField
import com.intellij.util.concurrency.AppExecutorUtil
import com.intellij.util.ui.JBUI
import com.intellij.util.ui.UIUtil
import java.awt.BorderLayout
import java.awt.FlowLayout
import java.awt.datatransfer.StringSelection
import java.io.File
import java.util.concurrent.TimeUnit
import javax.swing.BorderFactory
import javax.swing.Box
import javax.swing.BoxLayout
import javax.swing.ButtonGroup
import javax.swing.JButton
import javax.swing.JComponent
import javax.swing.JPanel

/** Uygulama düzeyindeki ayarlar: son seçilen agent, Local LLM adresi ve anahtarı. */
object GateSettings {
    private const val AGENT = "qualityagent.lastAgent"
    private const val LLM_URL = "qualityagent.localLlm.url"
    private val keyAttrs = CredentialAttributes(generateServiceName("QualityAgent", LLM_KEY_ENV))

    var lastAgent: AgentChoice
        get() = AgentChoice.of(PropertiesComponent.getInstance().getValue(AGENT)) ?: AgentChoice.COPILOT
        set(v) = PropertiesComponent.getInstance().setValue(AGENT, v.id)

    var llmUrl: String
        get() = PropertiesComponent.getInstance().getValue(LLM_URL, "")
        set(v) = PropertiesComponent.getInstance().setValue(LLM_URL, v.trim())

    /** Anahtar IDE'nin parola deposunda (macOS Keychain, Windows Credential Manager…) tutulur. */
    var llmKey: String?
        get() = PasswordSafe.instance.getPassword(keyAttrs)
        set(v) = PasswordSafe.instance.set(keyAttrs, v?.takeIf { it.isNotBlank() }?.let { Credentials("llm", it) })

    fun binary(): String = System.getenv("QUALITYAGENT_BIN") ?: "qualityagent"
    fun hookBinary(): String = System.getenv("QUALITYAGENT_HOOK_BIN") ?: "qa-hook"

    fun current(project: Project): GateSwitch {
        val sw = QualityAgent.root(project)?.let(::readSwitch)
        return GateSwitch(sw?.enabled ?: false, sw?.agent ?: lastAgent)
    }

    fun desiredArgs(project: Project): List<String> {
        val sw = current(project)
        return serveArgs(sw.agent, sw.enabled, llmUrl, QualityAgent.root(project), llmKey != null)
    }

    fun ensureDaemon(project: Project): Boolean {
        val env = llmKey?.let { mapOf(LLM_KEY_ENV to it) } ?: emptyMap()
        return QualityAgent.client.ensureDaemon(binary(), desiredArgs(project), env)
    }
}

/**
 * Basit arayüz (VS Code paneliyle aynı): üç seçenek, Quality Gate anahtarı, doğrulayıcı durumu ve
 * son kontrolün bulguları. Anahtar açıkken seçilen agent'ın ürettiği kod doğrulayıcılardan geçer;
 * bulgu varsa agent'a geri gönderilir. Kapalıyken hiçbir şey engellenmez.
 */
class GatePanel(private val project: Project) : JPanel(BorderLayout()) {
    private val radios = AgentChoice.entries.associateWith { JBRadioButton("<html><b>${it.label}</b><br><small>${it.detail}</small></html>") }
    private val toggle = JBCheckBox("Quality Gate")
    private val onoff = JBLabel().apply { foreground = UIUtil.getContextHelpForeground() }
    private val busy = JBLabel("Applying…").apply { isVisible = false }
    private val error = JBLabel().apply { foreground = JBColor.RED; isVisible = false }
    private val problems = vbox()
    private val llmBox = vbox()
    private val llmUrl = JBTextField().apply { emptyText.text = "http://localhost:11434/v1" }
    private val llmKey = JBPasswordField()
    private val gateway = JBLabel().apply { isVisible = false; toolTipText = "Click to copy" }
    @Volatile private var gatewayUrl: String? = null
    private val status = vbox()
    private val last = vbox()
    @Volatile private var applying = false
    @Volatile private var lastError: String? = null

    init {
        val content = vbox().apply {
            border = JBUI.Borders.empty(8, 12)
            add(heading("AI assistant"))
            val group = ButtonGroup()
            for ((agent, r) in radios) {
                group.add(r)
                r.addActionListener { if (r.isSelected) select(agent) }
                add(left(r))
            }
            llmBox.apply {
                add(heading("Local LLM"))
                add(left(JBLabel("OpenAI-compatible server URL (with /v1)")))
                add(llmUrl)
                add(left(JBLabel("API key (optional, stored in the IDE password safe)")))
                add(llmKey)
                add(left(JButton("Save").apply { addActionListener { saveLlm() } }))
                add(left(gateway))
            }
            add(llmBox)
            add(heading("Quality gate"))
            add(left(toggle))
            add(left(onoff))
            add(left(busy))
            add(left(error))
            add(problems)
            add(heading("Status"))
            add(status)
            add(last)
        }
        toggle.addActionListener { apply(GateSwitch(toggle.isSelected, GateSettings.current(project).agent)) }
        add(JBScrollPane(content).apply { border = BorderFactory.createEmptyBorder() }, BorderLayout.CENTER)
        llmUrl.text = GateSettings.llmUrl
        gateway.addMouseListener(object : java.awt.event.MouseAdapter() {
            override fun mouseClicked(e: java.awt.event.MouseEvent) {
                gatewayUrl?.let { CopyPasteManager.getInstance().setContents(StringSelection(it)) }
            }
        })
    }

    private fun select(agent: AgentChoice) {
        val sw = GateSettings.current(project)
        GateSettings.lastAgent = agent
        if (sw.agent == agent) return
        // Açıkken agent değiştirmek yeni agent'ın hook'larını kurar.
        apply(GateSwitch(sw.enabled, agent))
    }

    private fun saveLlm() {
        val url = llmUrl.text.trim()
        if (url.isNotEmpty() && !validLlmUrl(url)) {
            lastError = "Enter a valid http(s) URL, e.g. http://localhost:11434/v1"
            reload(); return
        }
        GateSettings.llmUrl = url
        val key = String(llmKey.password).takeIf { it.isNotBlank() }
        llmKey.text = ""
        lastError = null
        // Parola deposu EDT dışında yazılır (Keychain erişimi yavaş olabilir).
        AppExecutorUtil.getAppExecutorService().execute {
            key?.let { GateSettings.llmKey = it }
            val sw = GateSettings.current(project)
            ApplicationManager.getApplication().invokeLater { if (sw.enabled && sw.agent == AgentChoice.LOCAL_LLM) apply(sw) else reload() }
        }
    }

    /** Anahtarı uygular: hook'lar (chat + CLI), anahtar dosyası, gerekirse daemon/gateway. */
    private fun apply(next: GateSwitch) {
        val root = QualityAgent.root(project) ?: run { lastError = "Open a project folder first."; reload(); return }
        val agent = next.agent ?: GateSettings.lastAgent
        applying = true
        lastError = null
        reload()
        AppExecutorUtil.getAppExecutorService().execute {
            try {
                if (next.enabled) {
                    if (!isGitRepo(root)) error("This folder is not a git repository. Run `git init`, then turn the gate on.")
                    if (agent == AgentChoice.LOCAL_LLM && !validLlmUrl(GateSettings.llmUrl)) {
                        error("Enter your Local LLM server URL above and press Save, then turn the gate on.")
                    }
                    ensureLocalExclude(root)
                    for (t in agent.hookInstalls) run(listOf(GateSettings.hookBinary(), "install", t, root))
                }
                writeSwitch(root, GateSwitch(next.enabled, agent))
                GateSettings.lastAgent = agent
                if (next.enabled && !GateSettings.ensureDaemon(project)) {
                    error("QualityAgent could not start (see ~/.qualityagent/daemon.log).")
                }
            } catch (e: Exception) {
                lastError = e.message ?: e.toString()
                if (next.enabled) try { writeSwitch(root, GateSwitch(false, agent)) } catch (_: Exception) {}
            } finally {
                applying = false
                reload()
            }
        }
    }

    /** Durumu arka planda toplar, arayüzü EDT'de günceller. */
    fun reload() {
        AppExecutorUtil.getAppExecutorService().execute {
            val view = try { collect() } catch (e: Exception) { null }
            ApplicationManager.getApplication().invokeLater { if (view != null) render(view) }
        }
    }

    private data class Validator(val label: String, val ok: Boolean, val text: String)
    private data class LastCheck(val agent: String, val state: String, val outcome: String?, val repairs: String, val groups: List<FindingGroup>)
    private data class View(
        val sw: GateSwitch, val problems: List<String>, val running: Boolean, val validators: List<Validator>,
        val gatewayUrl: String?, val last: LastCheck?, val metrics: String?,
    )

    private fun collect(): View {
        val root = QualityAgent.root(project)
        val sw = GateSettings.current(project)
        val problems = mutableListOf<String>()
        if (root == null) problems += "Open a project folder to use QualityAgent."
        else if (!isGitRepo(root)) problems += "This folder is not a git repository (needed to undo blocked AI changes). Run `git init`."
        val running = QualityAgent.client.healthy()
        val validators = if (!running) emptyList() else try {
            QualityAgent.client.capabilities().getAsJsonArray("providers").map { it.asJsonObject }.map { p ->
                val h = p.getAsJsonObject("health")
                val ok = h.str("status") == "healthy"
                Validator(validatorLabel(p.str("id")), ok, if (ok) "ready" else h.str("reason").ifEmpty { h.str("status") })
            }
        } catch (e: Exception) {
            listOf(Validator("Validators", false, e.message ?: "unavailable"))
        }
        var last: LastCheck? = null
        if (running) {
            val wanted = (sw.agent ?: GateSettings.lastAgent).adapters
            val s = QualityAgent.sessions(project).firstOrNull { it.getAsJsonObject("agent").str("adapter") in wanted }
            if (s != null) {
                val d = try { QualityAgent.client.session(s.str("id"))["latestDecision"]?.takeIf { it.isJsonObject }?.asJsonObject } catch (_: Exception) { null }
                val findings = d?.getAsJsonArray("blockingFindings")?.map { it.asJsonObject } ?: emptyList()
                val repairs = s["repairCount"]?.asInt ?: 0
                last = LastCheck(
                    s.getAsJsonObject("agent").str("adapter"), s.str("state"), d?.str("outcome"),
                    if (repairs > 0) " · repair $repairs/${s["maxRepairLoops"]}" else "", groupFindings(findings),
                )
            }
        }
        val metrics = if (!running) null else try { metricsSummary(QualityAgent.client.metrics(30)) } catch (_: Exception) { null }
        return View(sw, problems, running, validators, QualityAgent.client.runtime()?.gatewayUrl, last, metrics)
    }

    private fun render(v: View) {
        val agent = v.sw.agent ?: GateSettings.lastAgent
        radios.forEach { (a, r) -> r.isSelected = a == agent; r.isEnabled = !applying }
        toggle.isSelected = v.sw.enabled
        toggle.isEnabled = !applying
        onoff.text = if (v.sw.enabled) "ON — AI code is checked by the validators and fixed by the assistant" else "OFF — nothing is checked"
        busy.isVisible = applying
        error.text = lastError?.let { "<html>${esc(it)}</html>" } ?: ""
        error.isVisible = lastError != null
        problems.removeAll()
        v.problems.forEach { problems.add(left(JBLabel("<html>⚠ ${esc(it)}</html>").apply { foreground = JBColor.RED })) }
        llmBox.isVisible = agent == AgentChoice.LOCAL_LLM
        val gw = v.gatewayUrl?.takeIf { agent == AgentChoice.LOCAL_LLM && v.sw.enabled }
        gateway.isVisible = gw != null
        gatewayUrl = gw
        if (gw != null) gateway.text = "<html>Set your client's base URL to <code>${esc(gw)}</code> (click to copy)</html>"
        status.removeAll()
        status.add(left(dot(v.running, idle = !v.running), JBLabel(if (v.running) "QualityAgent running" else "QualityAgent stopped")))
        v.validators.forEach { status.add(left(dot(it.ok), JBLabel("<html>${esc(it.label)} <font color='gray'>${esc(it.text)}</font></html>"))) }
        last.removeAll()
        val l = v.last
        if (l == null) {
            last.add(left(JBLabel("No AI changes checked yet.").apply { foreground = UIUtil.getContextHelpForeground() }))
        } else {
            val ok = l.outcome == "PASS" || l.outcome == "WAIVED"
            val bad = l.outcome == "FAIL" || l.outcome == "UNKNOWN"
            last.add(left(dot(ok, idle = !ok && !bad), JBLabel("<html>Last check (${esc(l.agent)}): <b>${esc(l.outcome ?: l.state)}</b> · ${esc(l.state.lowercase())}${esc(l.repairs)}</html>")))
            for (g in l.groups) {
                last.add(left(JBLabel("<html><b>${esc(g.label)}</b> <font color='gray'>${g.total} blocking</font></html>")))
                for (f in g.findings) {
                    last.add(left(JBLabel("<html>&nbsp;&nbsp;<small>${esc(f.severity)}</small> <code>${esc(f.rule)}</code> ${esc(f.message)} <font color='gray'>${esc(f.where)}</font></html>")))
                }
                if (g.total > g.findings.size) last.add(left(JBLabel("  … ${g.total - g.findings.size} more")))
            }
        }
        v.metrics?.let { last.add(left(JBLabel("<html>Last 30 days: ${esc(it)}</html>").apply { foreground = UIUtil.getContextHelpForeground() })) }
        revalidate(); repaint()
    }

    companion object {
        private fun vbox() = JPanel().apply { layout = BoxLayout(this, BoxLayout.Y_AXIS); alignmentX = LEFT_ALIGNMENT; isOpaque = false }
        private fun heading(t: String) = left(JBLabel(t.uppercase()).apply {
            foreground = UIUtil.getContextHelpForeground(); border = JBUI.Borders.empty(12, 0, 4, 0)
        })
        private fun left(vararg c: JComponent) = JPanel(FlowLayout(FlowLayout.LEFT, 4, 1)).apply {
            isOpaque = false; alignmentX = LEFT_ALIGNMENT; c.forEach { add(it) }
            maximumSize = java.awt.Dimension(Int.MAX_VALUE, preferredSize.height)
        }
        private fun dot(ok: Boolean, idle: Boolean = false) = JBLabel("●").apply {
            foreground = when { idle -> JBColor.GRAY; ok -> JBColor.GREEN.darker(); else -> JBColor.RED }
        }
        private fun esc(s: String) = s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

        fun isGitRepo(dir: String): Boolean = try {
            ProcessBuilder("git", "-C", dir, "rev-parse", "--show-toplevel").redirectErrorStream(true).start().waitFor() == 0
        } catch (_: Exception) {
            false
        }

        /** `.qualityagent/` kullanıcının .gitignore'una dokunmadan yerel exclude'a girer. */
        fun ensureLocalExclude(dir: String) {
            try {
                val p = ProcessBuilder("git", "-C", dir, "rev-parse", "--path-format=absolute", "--git-path", "info/exclude").start()
                    .inputStream.bufferedReader().readText().trim()
                val f = File(p)
                val cur = if (f.exists()) f.readText() else ""
                if (cur.lines().any { it.trim() == ".qualityagent/" }) return
                f.parentFile.mkdirs()
                f.writeText(cur + (if (cur.isNotEmpty() && !cur.endsWith("\n")) "\n" else "") + ".qualityagent/\n")
            } catch (_: Exception) {
            }
        }

        /** Komutu çalıştırır; başarısızsa çıktısıyla hata verir. */
        fun run(cmd: List<String>) {
            val p = ProcessBuilder(cmd).redirectErrorStream(true).start()
            val out = p.inputStream.bufferedReader().readText()
            if (!p.waitFor(60, TimeUnit.SECONDS)) { p.destroyForcibly(); error("${cmd.first()} timed out") }
            if (p.exitValue() != 0) error(out.trim().ifEmpty { "${cmd.joinToString(" ")} failed (${p.exitValue()})" })
        }
    }
}
