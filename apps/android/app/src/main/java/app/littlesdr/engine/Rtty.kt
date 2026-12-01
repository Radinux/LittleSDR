package app.littlesdr.engine

import kotlinx.serialization.Serializable
import kotlinx.serialization.json.Json

/** RTTY decoder on the USB / LSB sound (engine rttyJson): settings, state and the text so far */
@Serializable
data class RttyState(
    val enabled: Boolean = false,
    val text: String = "",
    /** The engine's mode (Usb, Lsb…): the decoder works on single sideband sound */
    val mode: String = "",
    val baud: Double = 45.45,
    val shift: Double = 170.0,
    /** Audio frequency between the two tones (Hz) */
    val center: Double = 2210.0,
    /** -1 found automatically, 0 normal, 1 reversed */
    val polarity: Int = -1,
    /** The polarity being decoded is the reversed one */
    val reversed: Boolean = false,
    val ita2: Boolean = false,
    val squelch: Boolean = true,
    /** The squelch lets text through */
    val open: Boolean = false,
    /** Share of the sound on the two tones (~0.8 on RTTY, ~0.1 on noise) */
    val tones: Double = 0.0,
) {
    companion object {
        private val json = Json { ignoreUnknownKeys = true }
        fun parse(s: String): RttyState = runCatching { json.decodeFromString(serializer(), s) }.getOrDefault(RttyState())
    }
}
