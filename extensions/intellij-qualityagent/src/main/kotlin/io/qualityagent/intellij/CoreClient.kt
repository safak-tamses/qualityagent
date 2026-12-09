package io.qualityagent.intellij

import com.google.gson.Gson
import com.google.gson.JsonElement
import com.google.gson.JsonObject
import com.google.gson.JsonParser
import java.io.File
import java.net.URI
import java.net.http.HttpClient
import java.net.http.HttpRequest
import java.net.http.HttpResponse
import java.time.Duration

/** Yerel Core istemcisi: ~/.qualityagent/runtime.json (port + token, 0600), yalnızca 127.0.0.1. */
class CoreClient(private val home: File = defaultHome()) {
    private val http: HttpClient = HttpClient.newBuilder().connectTimeout(Duration.ofSeconds(2)).build()
    private val gson = Gson()

    data class Runtime(val port: Int, val token: String)

    fun runtime(): Runtime? = try {
        val o = JsonParser.parseString(File(home, "runtime.json").readText()).asJsonObject
        Runtime(o["port"].asInt, o["token"].asString)
    } catch (_: Exception) {
        null
    }

    fun healthy(): Boolean = try {
        val rt = runtime() ?: return false
        val r = http.send(HttpRequest.newBuilder(URI("http://127.0.0.1:${rt.port}/v1/health")).timeout(Duration.ofSeconds(2)).GET().build(),
            HttpResponse.BodyHandlers.ofString())
        r.statusCode() == 200
    } catch (_: Exception) {
        false
    }

    private fun call(method: String, path: String, body: Any? = null, timeoutSec: Long = 600): JsonElement {
        val rt = runtime() ?: throw IllegalStateException("QualityAgent daemon is not running")
        val pub = if (body == null) HttpRequest.BodyPublishers.noBody() else HttpRequest.BodyPublishers.ofString(gson.toJson(body))
        val req = HttpRequest.newBuilder(URI("http://127.0.0.1:${rt.port}/v1$path"))
            .timeout(Duration.ofSeconds(timeoutSec))
            .header("authorization", "Bearer ${rt.token}")
            .header("content-type", "application/json")
            .method(method, pub)
            .build()
        val r = http.send(req, HttpResponse.BodyHandlers.ofString())
        val json = if (r.body().isBlank()) JsonObject() else JsonParser.parseString(r.body())
        if (r.statusCode() >= 300) {
            val msg = (json as? JsonObject)?.get("error")?.asString ?: r.body()
            throw IllegalStateException("HTTP ${r.statusCode()}: $msg")
        }
        return json
    }

    /** SonarQube for IDE'nin henüz tanımadığı dosyalar (mutlak yollar); bkz. docs/phase0-results.md. */
    fun ideOpenRequests(): List<String> =
        call("GET", "/ide/open-requests", null, 2).asJsonObject["paths"]?.asJsonArray?.map { it.asString } ?: emptyList()

    data class SyncRequest(val path: String, val sha256: String)

    /** Buffer ↔ disk el sıkışması: workspace köklerini bildirir, karşılaştırılacak dosyaları alır. */
    fun ideSync(client: String, roots: List<String>): List<SyncRequest> =
        call("POST", "/ide/sync", mapOf("client" to client, "roots" to roots), 2).asJsonObject["requests"]?.asJsonArray
            ?.map { it.asJsonObject.let { o -> SyncRequest(o["path"].asString, o["sha256"].asString) } } ?: emptyList()

    fun ideSyncAcks(acks: List<Map<String, Any>>) {
        call("POST", "/ide/sync-acks", mapOf("acks" to acks), 2)
    }

    fun sessions(limit: Int = 50) = call("GET", "/sessions?limit=$limit").asJsonArray.map { it.asJsonObject }
    fun session(id: String) = call("GET", "/sessions/$id").asJsonObject
    fun create(path: String, adapter: String, isolation: String) =
        call("POST", "/sessions", mapOf("path" to path, "adapter" to adapter, "isolation" to isolation)).asJsonObject
    fun validate(id: String) = call("POST", "/sessions/$id/validate", emptyMap<String, Any>()).asJsonObject
    fun promote(id: String) = call("POST", "/sessions/$id/promote", mapOf("overrideUnverified" to false)).asJsonObject
    fun cancel(id: String) = call("POST", "/sessions/$id/cancel", emptyMap<String, Any>()).asJsonObject
    fun runManaged(path: String, prompt: String) = call("POST", "/runtime/runs", mapOf("path" to path, "prompt" to prompt)).asJsonObject
    fun run(id: String) = call("GET", "/runtime/runs/$id").asJsonObject
    fun event(id: String, eventType: String, payload: Map<String, Any>) = call(
        "POST", "/sessions/$id/events",
        mapOf(
            "eventId" to "evt_${System.nanoTime()}", "eventType" to eventType, "schemaVersion" to "1.0",
            "occurredAt" to java.time.Instant.now().toString(), "correlationId" to "cor_${System.nanoTime()}",
            "source" to mapOf("type" to "ide-client", "id" to "intellij-qualityagent", "version" to "0.1.0"),
            "payload" to payload,
        ),
    ).asJsonObject

    /** Daemon çalışmıyorsa başlatır. */
    fun ensureDaemon(binary: String = "qualityagent"): Boolean {
        if (healthy()) return true
        try {
            ProcessBuilder(binary, "serve").redirectErrorStream(true)
                .redirectOutput(File(home.apply { mkdirs() }, "daemon.log")).start()
        } catch (_: Exception) {
            return false
        }
        repeat(40) {
            Thread.sleep(250)
            if (healthy()) return true
        }
        return false
    }

    companion object {
        fun defaultHome(): File = System.getenv("QUALITYAGENT_HOME")?.let(::File) ?: File(System.getProperty("user.home"), ".qualityagent")
    }
}

/** Oturum özet satırı. */
fun JsonObject.str(k: String): String = this[k]?.takeIf { !it.isJsonNull }?.asString ?: ""
