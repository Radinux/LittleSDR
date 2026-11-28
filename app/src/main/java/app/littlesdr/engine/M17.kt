package app.littlesdr.engine

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** A station heard in M17 */
@Serializable
data class M17Heard(
    val src: String = "",
    val dst: String = "",
    /** Channel access number (0 - 15), like a CTCSS for M17 */
    val can: Int = 0,
    val voice: Boolean = true,
    val encrypted: Boolean = false,
    /** Unix seconds */
    val start: Double = 0.0,
    val last: Double = 0.0,
) {
    /** "ALL" (broadcast) reads better as "tous" */
    val to: String get() = if (dst == "ALL") "tous" else dst
}

/** What the engine's M17 receiver reads */
@Serializable
data class M17State(
    val active: Boolean = false,
    /** A transmission is coming in */
    val receiving: Boolean = false,
    val current: M17Heard? = null,
    val heard: List<M17Heard> = emptyList(),
    val frames: Long = 0,
    /** Bit error rate of the last frames (0 - 1) */
    val ber: Double = 0.0,
    /** Codec2 could not be loaded: no voice */
    val codecError: String? = null,
) {
    companion object {
        private val json = Json { ignoreUnknownKeys = true; coerceInputValues = true }
        fun parse(s: String): M17State = runCatching { json.decodeFromString(serializer(), s) }.getOrDefault(M17State())
    }
}
