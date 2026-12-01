package app.littlesdr.data

import app.littlesdr.engine.GeoPoint
import app.littlesdr.engine.Maidenhead
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import kotlinx.serialization.json.Json
import kotlinx.serialization.json.JsonObject
import kotlinx.serialization.json.doubleOrNull
import kotlinx.serialization.json.intOrNull
import kotlinx.serialization.json.jsonArray
import kotlinx.serialization.json.jsonObject
import kotlinx.serialization.json.jsonPrimitive
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL

/**
 * Where a network receiver's antenna is: FT8 distances, the VOR beacons around and ADS-B are
 * measured from there, not from the operator. KiwiSDR tells it on its /status page (GPS, else
 * its locator); SpyServer through the airspy.com directory, where public servers register.
 */
object RemoteLocation {
    private val cache = HashMap<String, GeoPoint?>()
    private val json = Json { ignoreUnknownKeys = true; isLenient = true }

    suspend fun of(source: String, hostPort: String): GeoPoint? {
        val key = "$source|${hostPort.trim().lowercase()}"
        synchronized(cache) { if (key in cache) return cache[key] }
        val p = withContext(Dispatchers.IO) {
            runCatching {
                when (source) {
                    "KiwiSDR" -> kiwi(hostPort.trim())
                    "SpyServer" -> spyServer(hostPort.trim())
                    else -> null
                }
            }.getOrNull()
        }
        // A failure is not remembered: the next start tries again
        if (p != null) synchronized(cache) { cache[key] = p }
        return p
    }

    private fun get(url: String): String {
        val conn = URL(url).openConnection() as HttpURLConnection
        conn.connectTimeout = 5_000
        conn.readTimeout = 8_000
        try {
            return conn.inputStream.bufferedReader().readText()
        } finally {
            conn.disconnect()
        }
    }

    private val KIWI_GPS = Regex("""^gps=\(\s*(-?[\d.]+)\s*,\s*(-?[\d.]+)\s*\)""", RegexOption.MULTILINE)
    private val KIWI_GRID = Regex("""^grid=([A-Ra-r]{2}\d{2}(?:[A-Xa-x]{2})?)""", RegexOption.MULTILINE)

    private fun kiwi(hostPort: String): GeoPoint? {
        val status = get("http://$hostPort/status")
        KIWI_GPS.find(status)?.let { m ->
            val lat = m.groupValues[1].toDoubleOrNull()
            val lon = m.groupValues[2].toDoubleOrNull()
            if (lat != null && lon != null && (lat != 0.0 || lon != 0.0)) return GeoPoint(lat, lon)
        }
        return KIWI_GRID.find(status)?.let { Maidenhead.toLatLon(it.groupValues[1]) }
    }

    private fun spyServer(hostPort: String): GeoPoint? {
        val host = hostPort.removePrefix("sdr://").substringBeforeLast(':').lowercase()
        val port = hostPort.substringAfterLast(':', "5555").toIntOrNull() ?: 5555
        // The directory lists addresses as registered: a name or an IP, matched either way
        val ips = runCatching { InetAddress.getAllByName(host).map { it.hostAddress } }.getOrDefault(emptyList()).toSet()
        val servers = json.parseToJsonElement(get("https://airspy.com/directory/status.json")).jsonObject["servers"]?.jsonArray ?: return null
        for (e in servers) {
            val o = e as? JsonObject ?: continue
            val h = o["streamingHost"]?.jsonPrimitive?.content?.lowercase() ?: continue
            if (o["streamingPort"]?.jsonPrimitive?.intOrNull != port) continue
            if (h != host && h !in ips) continue
            val loc = o["antennaLocation"]?.jsonObject ?: continue
            val lat = loc["lat"]?.jsonPrimitive?.doubleOrNull ?: continue
            val lon = loc["long"]?.jsonPrimitive?.doubleOrNull ?: continue
            if (lat != 0.0 || lon != 0.0) return GeoPoint(lat, lon)
        }
        return null
    }
}
