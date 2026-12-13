package io.qualityagent.intellij

import com.google.gson.JsonParser
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.nio.file.Files

class GateLogicTest {
    @Test
    fun switchFileRoundTripsWithTheSameFormatAsVsCode() {
        val dir = Files.createTempDirectory("qa-gate").toFile()
        assertNull(readSwitch(dir.path))
        writeSwitch(dir.path, GateSwitch(true, AgentChoice.CLAUDE))
        val raw = JsonParser.parseString(dir.resolve(SWITCH_FILE).readText()).asJsonObject
        assertEquals(true, raw["enabled"].asBoolean)
        assertEquals("claude", raw["agent"].asString)
        assertEquals(GateSwitch(true, AgentChoice.CLAUDE), readSwitch(dir.path))
        dir.resolve(SWITCH_FILE).writeText("""{"enabled":"yes"}""")
        assertNull("bozuk anahtar dosyası yok sayılır", readSwitch(dir.path))
        dir.deleteRecursively()
    }

    @Test
    fun agentsMapToHooksAndAdapters() {
        assertEquals(listOf("copilot", "copilot-cli"), AgentChoice.COPILOT.hookInstalls)
        assertEquals(listOf("claude-code"), AgentChoice.CLAUDE.hookInstalls)
        assertTrue(AgentChoice.LOCAL_LLM.hookInstalls.isEmpty())
        assertEquals(listOf("llm-gateway"), AgentChoice.LOCAL_LLM.adapters)
        assertEquals(AgentChoice.LOCAL_LLM, AgentChoice.of("local-llm"))
        assertNull(AgentChoice.of("cursor"))
    }

    @Test
    fun gatewayStartsOnlyForAnEnabledLocalLlmWithAValidUrl() {
        assertEquals(listOf("serve"), serveArgs(AgentChoice.CLAUDE, true, "http://x/v1", "/r", false))
        assertEquals(listOf("serve"), serveArgs(AgentChoice.LOCAL_LLM, false, "http://x/v1", "/r", false))
        assertEquals(listOf("serve"), serveArgs(AgentChoice.LOCAL_LLM, true, "not a url", "/r", false))
        val a = serveArgs(AgentChoice.LOCAL_LLM, true, " http://localhost:11434/v1/ ", "/r", true)
        assertEquals(
            listOf("serve", "--gateway-upstream", "http://localhost:11434/v1", "--gateway-workspace", "/r", "--gateway-key-env", LLM_KEY_ENV),
            a,
        )
        assertTrue(wantsGateway(a))
        assertFalse(validLlmUrl("ftp://x"))
    }

    @Test
    fun findingsAreGroupedPerValidatorMostSevereFirst() {
        fun f(provider: String, rule: String, sev: String, line: Int) = JsonParser.parseString(
            """{"source":{"provider":"$provider","ruleId":"$rule"},"severity":"$sev","message":"$rule","location":{"path":"a.js","startLine":$line}}""",
        ).asJsonObject
        val groups = groupFindings(
            listOf(
                f("sonarqube-ide", "javascript:S1523", "critical", 4),
                f("sast", "qa.weak-hash.js", "major", 7),
                f("secrets", "secrets:stripe-key", "blocker", 2),
                f("sonarqube-ide", "javascript:S4790", "major", 7),
                f("sonarqube-ide", "javascript:S1481", "minor", 9),
            ),
            perGroup = 2,
        )
        assertEquals(listOf("secrets", "sonarqube-ide", "sast"), groups.map { it.provider })
        assertEquals("Secret detection", groups[0].label)
        assertEquals(3, groups[1].total)
        assertEquals(listOf("javascript:S1523", "javascript:S4790"), groups[1].findings.map { it.rule })
        assertEquals("a.js:4", groups[1].findings[0].where)
        assertEquals("CRITICAL", groups[1].findings[0].severity)
    }

    @Test
    fun metricsSummaryMatchesVsCode() {
        assertEquals(null, metricsSummary(null))
        val m = com.google.gson.JsonParser.parseString(
            """{"verifiedTurns":88,"catchRate":0.545,"sessionsWithFail":29,"autoFixedSessions":21,"autoFixRate":0.724,"avgRepairRounds":1.29,"topRules":[{"rule":"javascript:S4790","count":14}]}""",
        ).asJsonObject
        assertEquals("88 checks · blocked 55% · fixed by the assistant 72% (21/29, avg 1.3 rounds) · top rule javascript:S4790 (14)", metricsSummary(m))
        assertEquals(null, metricsSummary(com.google.gson.JsonParser.parseString("""{"verifiedTurns":0}""").asJsonObject))
    }
}
