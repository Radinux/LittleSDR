package app.littlesdr.engine

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/**
 * The radio engine (LittleSDR Engine), apart from the app: its own version (the number of
 * additions made to it), the commit it was built from, and what this build can do.
 */
@Serializable
data class EngineInfo(
    val version: String = "",
    val commit: String = "",
    val receivers: List<String> = emptyList(),
    val modes: List<String> = emptyList(),
    /** AAC decoder (FAAD2, DAB+ and DRM) */
    val aac: Boolean = false,
    /** xHE-AAC decoder (libxaac, DRM) */
    val xheaac: Boolean = false,
) {
    companion object {
        private val json = Json { ignoreUnknownKeys = true }
        fun parse(s: String): EngineInfo = runCatching { json.decodeFromString(serializer(), s) }.getOrDefault(EngineInfo())
    }
}
