package app.littlesdr.ui

import app.littlesdr.engine.M17State
import app.littlesdr.engine.VorState
import app.littlesdr.engine.VorStation
import app.littlesdr.engine.VorStations
import app.littlesdr.engine.hfBandAt
import androidx.compose.ui.graphics.asImageBitmap
import app.littlesdr.engine.DAB_CHANNELS
import app.littlesdr.engine.DabService
import app.littlesdr.engine.DigitalState
import app.littlesdr.engine.ADSB_FREQUENCY
import app.littlesdr.engine.AdsbState
import app.littlesdr.engine.LRPT_SATELLITES
import app.littlesdr.engine.LrptState
import app.littlesdr.ui.components.AppSpace
import kotlinx.coroutines.currentCoroutineContext

import android.app.Application
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import app.littlesdr.LittleSdrApp
import app.littlesdr.data.AppData
import app.littlesdr.data.EiBiEntry
import app.littlesdr.data.PhoneLocation
import app.littlesdr.data.Appearance
import app.littlesdr.data.DisplaySettings
import app.littlesdr.data.Memory
import app.littlesdr.engine.AdvancedOptions
import app.littlesdr.engine.Engine
import app.littlesdr.data.KiwiDirectory
import app.littlesdr.data.Storage
import app.littlesdr.data.KiwiServer
import app.littlesdr.data.RemoteLocation
import app.littlesdr.engine.CwState
import app.littlesdr.engine.SstvState
import app.littlesdr.engine.RecorderState
import app.littlesdr.engine.Ft8Link
import app.littlesdr.engine.Ft8Message
import app.littlesdr.engine.Ft8State
import app.littlesdr.engine.Ft8Station
import app.littlesdr.engine.Ft8Traffic
import app.littlesdr.engine.GeoPoint
import app.littlesdr.engine.Maidenhead
import app.littlesdr.engine.PresetEntry
import app.littlesdr.engine.RdsInfo
import app.littlesdr.engine.NativeBridge
import app.littlesdr.engine.Mode
import app.littlesdr.engine.RadioState
import app.littlesdr.engine.RttyState
import app.littlesdr.engine.SmAction
import app.littlesdr.engine.SmWidget
import app.littlesdr.service.RadioService
import android.graphics.Bitmap
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.withContext
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.SharingStarted
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.collectLatest
import kotlinx.coroutines.flow.combine
import kotlinx.coroutines.flow.distinctUntilChanged
import kotlinx.coroutines.flow.first
import kotlinx.coroutines.flow.map
import kotlinx.coroutines.flow.stateIn
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch

/** Visible part of the spectrum, relative to the hardware center frequency (Hz). */
data class ViewState(val bandwidth: Double = 0.0, val offset: Double = 0.0)

class RadioViewModel(app: Application) : AndroidViewModel(app) {
    private val littleApp = app as LittleSdrApp
    private val store = littleApp.store

    val ready = Engine.ready
    val state: StateFlow<RadioState> = Engine.state
    val signalDb: StateFlow<Float> = Engine.signalDb
    val sources = Engine.sources
    val selectedSource = Engine.selectedSource
    val usbDevice = littleApp.usb.connected

    val data: StateFlow<AppData> = store.data.stateIn(viewModelScope, SharingStarted.Eagerly, AppData())

    private val _view = MutableStateFlow(ViewState())
    val view: StateFlow<ViewState> = _view.asStateFlow()

    /** Tuning step per mode (Hz), defaults from [Mode.defaultStep]. */
    private val _steps = MutableStateFlow<Map<Mode, Double>>(emptyMap())
    val steps: StateFlow<Map<Mode, Double>> = _steps.asStateFlow()

    private val _sourceMenu = MutableStateFlow<List<SmWidget>>(emptyList())
    val sourceMenu: StateFlow<List<SmWidget>> = _sourceMenu.asStateFlow()

    /** Antenna position of the network receiver in use (KiwiSDR, SpyServer), when it is known */
    private val _remotePosition = MutableStateFlow<GeoPoint?>(null)
    val remotePosition: StateFlow<GeoPoint?> = _remotePosition.asStateFlow()

    // ---- FM broadcast space (declared early: the polling loop started in init reads them)
    /** An FM station: frequency, and its RDS name once heard */
    data class FmStation(val hz: Double, val name: String?)
    private val fmPrefs = app.getSharedPreferences("fm", android.content.Context.MODE_PRIVATE)
    private val _fmStations = MutableStateFlow(
        fmPrefs.getString("stations", "").orEmpty().split(';').mapNotNull { e ->
            val (hz, name) = e.split('|', limit = 2).let { it[0].toDoubleOrNull() to it.getOrNull(1)?.ifBlank { null } }
            hz?.let { FmStation(it, name) }
        }.sortedBy { it.hz },
    )
    val fmStations: StateFlow<List<FmStation>> = _fmStations.asStateFlow()
    /** Band scan progress (0..1), null when none runs */
    private val _fmScan = MutableStateFlow<Float?>(null)
    val fmScan: StateFlow<Float?> = _fmScan.asStateFlow()
    private var fmJob: Job? = null
    private var fmLastPs = ""

    /** Gain sliders and AGC switches of the current receiver, shown on the main panel. */
    val gainControls: StateFlow<List<SmWidget>> = sourceMenu
        .map { menu -> menu.filter(::isGainControl) }
        .distinctUntilChanged()
        .stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    /** Gain block plus the bias-tee switch: what the DRM screen needs for an active HF antenna */
    val receiverControls: StateFlow<List<SmWidget>> = sourceMenu
        .map { menu -> menu.filter { isGainControl(it) || (it is SmWidget.Checkbox && ("bias" in it.id.lowercase() || "bias" in it.label.lowercase())) } }
        .distinctUntilChanged()
        .stateIn(viewModelScope, SharingStarted.Eagerly, emptyList())

    private fun isGainControl(w: SmWidget): Boolean {
        val gainWords = listOf("gain", "lna", "vga", "mixer", "attenuat")
        return when (w) {
            // Unlabelled sliders are recognised by their id (SpyServer: "##spyserver_source_gain")
            is SmWidget.SliderInt -> "${w.title ?: w.label} ${w.id}".lowercase().let { t -> gainWords.any { it in t } }
            is SmWidget.SliderFloat -> "${w.title ?: w.label} ${w.id}".lowercase().let { t -> gainWords.any { it in t } }
            is SmWidget.Checkbox -> "agc" in w.label.lowercase()
            else -> false
        }
    }
    private var menuPoller: Job? = null

    // Renderer colors (fill, line, background), set from the Compose theme
    private var displayColors = Triple(0x598CB4FF.toInt(), 0xFFCAD6FF.toInt(), 0xFF0C0E13.toInt())

    private val _advanced = MutableStateFlow(AdvancedOptions())
    val advanced: StateFlow<AdvancedOptions> = _advanced.asStateFlow()

    /** RDS of the station being received (WFM only), empty otherwise. */
    // ---- EiBi: shortwave broadcasts on the tuned frequency right now
    private val eibiRepo = littleApp.eibi
    private val _eibi = MutableStateFlow<List<EiBiEntry>>(emptyList())
    val eibi: StateFlow<List<EiBiEntry>> = _eibi.asStateFlow()

    data class EiBiStatus(val season: String = "", val count: Int = 0, val updated: Long = 0, val updating: Boolean = false)
    private val _eibiStatus = MutableStateFlow(EiBiStatus())
    val eibiStatus: StateFlow<EiBiStatus> = _eibiStatus.asStateFlow()

    fun updateEibi(force: Boolean = true) = viewModelScope.launch {
        _eibiStatus.value = _eibiStatus.value.copy(updating = true)
        val ok = eibiRepo.ensure(force)
        _eibiStatus.value = EiBiStatus(eibiRepo.loadedSeason.uppercase(), eibiRepo.count, eibiRepo.lastUpdate(), false)
        if (force && !ok) _error.value = "Impossible de télécharger les horaires EiBi (réseau ?)"
    }

    private val _rds = MutableStateFlow(RdsInfo())
    val rds: StateFlow<RdsInfo> = _rds.asStateFlow()

    private val _ft8 = MutableStateFlow(Ft8State())
    val ft8: StateFlow<Ft8State> = _ft8.asStateFlow()
    private var ft8Poller: Job? = null

    private val _ft8Traffic = MutableStateFlow(Ft8Traffic(emptyList(), emptyList()))
    val ft8Traffic: StateFlow<Ft8Traffic> = _ft8Traffic.asStateFlow()
    private val gridCache = HashMap<String, String>()          // callsign -> last locator seen
    private val countryCache = HashMap<String, GeoPoint?>()    // callsign -> CTY country position

    private val _error = MutableStateFlow<String?>(null)
    val error: StateFlow<String?> = _error.asStateFlow()

    init {
        // Keep the VFO inside the visible span when it is tuned elsewhere
        viewModelScope.launch {
            Engine.state.map { it.vfoOffset }.distinctUntilChanged().collect { followVfo() }
        }
        // Automatic FM bandwidth: measure, smooth, apply only meaningful changes
        viewModelScope.launch {
            var smoothed = 0.0
            while (isActive) {
                delay(250)
                val s = state.value
                val m = s.mode
                if (!data.value.radio.autoBandwidth || !s.playing || (m != Mode.NFM && m != Mode.WFM)) {
                    smoothed = 0.0
                    continue
                }
                val r = m.bandwidthRange
                val est = Engine.call { NativeBridge.estimateBandwidth(r.start.toDouble(), r.endInclusive.toDouble()) }.toDouble()
                if (est <= 0) continue
                smoothed = if (smoothed == 0.0) est else smoothed * 0.7 + est * 0.3
                val step = m.bandwidthStep.toDouble()
                val target = snap(smoothed, step).coerceIn(r.start.toDouble(), r.endInclusive.toDouble())
                if (kotlin.math.abs(target - s.vfoBandwidth) >= maxOf(step, s.vfoBandwidth * 0.06)) {
                    Engine.setBandwidth(target.toFloat())
                }
            }
        }
        // Source settings feed the gain block of the main panel: keep them fresh
        viewModelScope.launch {
            while (isActive) {
                if (Engine.ready.value) _sourceMenu.value = Engine.sourceMenu()
                delay(2000)
            }
        }
        viewModelScope.launch {
            Engine.state.map { it.playing }.distinctUntilChanged().collect {
                if (Engine.ready.value) _sourceMenu.value = Engine.sourceMenu()
            }
        }
        // A network receiver's position replaces the operator's for FT8, VOR and ADS-B: the
        // signals are heard there. Looked up once per server (KiwiSDR /status, airspy.com list).
        viewModelScope.launch {
            combine(selectedSource, _sourceMenu) { src, menu ->
                val id = when (src) {
                    "KiwiSDR" -> "kiwi_site"
                    "SpyServer" -> "spy_host"
                    else -> null
                }
                src to id?.let { k -> menu.filterIsInstance<SmWidget.InputText>().firstOrNull { it.id == k }?.value?.trim() }
            }.distinctUntilChanged().collectLatest { (src, host) ->
                val p = if (host.isNullOrBlank()) null else RemoteLocation.of(src, host)
                _remotePosition.value = p
                Engine.ready.first { it }
                Engine.setOptionString("receiver.position", p?.let { "${it.lat},${it.lon}" } ?: "")
            }
        }
        // EiBi: load (download if needed), then match the VFO against the schedule every second
        viewModelScope.launch {
            updateEibi(force = false).join()
            while (isActive) {
                val s = state.value
                _eibi.value = if (s.vfoFrequency < 30e6 && s.mode != Mode.WFM) {
                    eibiRepo.lookup(s.vfoFrequency, 2_500.0, java.time.ZonedDateTime.now(java.time.ZoneOffset.UTC))
                } else emptyList()
                delay(1000)
            }
        }
        // RDS: poll once a second while receiving WFM; forget it when tuning elsewhere
        viewModelScope.launch {
            var lastFreq = 0.0
            while (isActive) {
                val s = state.value
                if (kotlin.math.abs(s.vfoFrequency - lastFreq) > 50_000) {
                    _rds.value = RdsInfo()
                    lastFreq = s.vfoFrequency
                }
                if (Engine.ready.value && s.playing && s.mode == Mode.WFM) _rds.value = Engine.rds()
                else if (_rds.value.hasData) _rds.value = RdsInfo()
                delay(1000)
            }
        }
        // Automatic locator: refresh from the phone's position once the engine is up
        viewModelScope.launch {
            Engine.ready.first { it }
            if (store.data.first().operator.autoLocator) updateLocatorFromPosition()
        }
        // Demodulator options depend on the mode: refresh them when it changes
        viewModelScope.launch {
            Engine.state.map { it.mode }.distinctUntilChanged().collect { refreshAdvanced() }
        }
        // Push display preferences to the renderer
        viewModelScope.launch {
            data.map { it.display }.distinctUntilChanged().collect { applyDisplay(it) }
        }
    }

    // ------------------------------------------------------------------ spaces (SDR / DAB+ DRM / LRPT)
    private val spacePrefs = app.getSharedPreferences("spaces", android.content.Context.MODE_PRIVATE)
    private val _space = MutableStateFlow(AppSpace.entries.getOrNull(spacePrefs.getInt("space", 0)) ?: AppSpace.SDR)
    val space: StateFlow<AppSpace> = _space.asStateFlow()

    // After _space (initialised above): the default view again on a new sample rate (source or
    // rate change), a new space, and in DRM / LRPT a new band or centre: the full span, or just
    // the band that matters
    // A server spectrum that only changed its zoom or place (KiwiSDR, SpyServer answering a
    // pinch or a retune) keeps the view on the same frequencies: else each zoom step would
    // snap back to the server's whole new span.
    init {
        viewModelScope.launch {
            var prev: Pair<RadioState, Any?>? = null
            combine(Engine.state, _space) { st, sp ->
                val band = focusBand(sp, st.vfoFrequency)
                if (band == null) listOf(sp, st.sampleRate) else listOf(sp, st.sampleRate, st.centerFrequency, band)
            }.distinctUntilChanged().collect { key ->
                val s = state.value
                val p = prev
                val sameSpace = key.first()
                prev = s to sameSpace
                if (s.sampleRate <= 0) return@collect
                if (p != null && p.second == sameSpace && p.first.serverSpectrum && s.serverSpectrum && p.first.sampleRate > 0 &&
                    focusBand(_space.value, p.first.vfoFrequency) == focusBand(_space.value, s.vfoFrequency)
                ) {
                    val v = _view.value
                    val abs = p.first.centerFrequency + v.offset
                    setView(v.bandwidth, abs - s.centerFrequency)
                } else defaultView()
            }
        }
    }

    private fun lastFreq(m: Mode, default: Double): Double =
        Double.fromBits(spacePrefs.getLong("freq_${m.name}", default.toRawBits()))

    private fun rememberCurrent() {
        val s = state.value
        val m = s.mode ?: return
        spacePrefs.edit().putLong("freq_${m.name}", s.vfoFrequency.toRawBits()).putInt("mode_${_space.value.name}", m.ordinal).apply()
    }

    private fun defaultFreq(m: Mode) = when (m) {
        Mode.DAB -> DAB_CHANNELS.first { it.name == "11D" }.hz
        Mode.DRM -> 13_790_000.0
        Mode.LRPT -> LRPT_SATELLITES.first().hz
        Mode.ADSB -> ADSB_FREQUENCY
        // The nearest beacon, else the middle of the band
        Mode.VOR -> receiverPosition()?.let { p -> VorStations.nearest(_vorStations.value, p, 1).firstOrNull()?.hz } ?: 113_000_000.0
        else -> 100_000_000.0
    }

    /** Switches the interface; each space comes back to its own mode and frequency */
    fun setSpace(target: AppSpace) {
        if (target == _space.value) return
        // An FM fallback belongs to the DAB screen: it ends with it
        if (_fmBackup.value != null) {
            _fmBackup.value = null
            followJob?.cancel()
        }
        rememberCurrent()
        _space.value = target
        spacePrefs.edit().putInt("space", target.ordinal).apply()
        val fallback = when (target) {
            AppSpace.SDR -> Mode.WFM
            AppSpace.DAB -> Mode.DAB
            AppSpace.DRM -> Mode.DRM
            AppSpace.LRPT -> Mode.LRPT
            AppSpace.ADSB -> Mode.ADSB
            AppSpace.VOR -> Mode.VOR
            AppSpace.FM -> Mode.WFM
        }
        val saved = Mode.of(spacePrefs.getInt("mode_${target.name}", -1))
        val mode = saved?.takeIf { target.accepts(it) } ?: fallback
        switchTo(mode)
        // FM: in the broadcast band, where it was last listened to
        if (target == AppSpace.FM && state.value.vfoFrequency !in FM_BAND) {
            tune(Double.fromBits(fmPrefs.getLong("freq", 98.0e6.toRawBits())).takeIf { it in FM_BAND } ?: 98.0e6)
        }
    }

    private fun switchTo(mode: Mode) {
        _digital.value = DigitalState()
        _slide.value = null
        Engine.setMode(mode)
        tune(lastFreq(mode, defaultFreq(mode)))
    }

    // ---- DRM: the stations received here, remembered (name, frequency, last heard)
    private val _drmHeard = MutableStateFlow(
        runCatching { kotlinx.serialization.json.Json.decodeFromString<List<app.littlesdr.engine.DrmHeard>>(spacePrefs.getString("drm_heard", "[]")!!) }
            .getOrDefault(emptyList()),
    )
    val drmHeard: StateFlow<List<app.littlesdr.engine.DrmHeard>> = _drmHeard.asStateFlow()

    private fun drmWatch(d: DigitalState) {
        if (!d.synced || d.station.isBlank()) return
        val hz = Math.round(state.value.vfoFrequency / 1_000.0) * 1_000.0
        val now = System.currentTimeMillis()
        val old = _drmHeard.value.firstOrNull { it.hz == hz }
        // Written at most once a minute per station
        if (old != null && old.name == d.station && now - old.last < 60_000) return
        _drmHeard.value = (_drmHeard.value.filter { it.hz != hz } + app.littlesdr.engine.DrmHeard(d.station, hz, now)).sortedBy { it.hz }
        spacePrefs.edit().putString("drm_heard", kotlinx.serialization.json.Json.encodeToString(_drmHeard.value)).apply()
    }

    fun forgetDrm(h: app.littlesdr.engine.DrmHeard) {
        _drmHeard.value = _drmHeard.value - h
        spacePrefs.edit().putString("drm_heard", kotlinx.serialization.json.Json.encodeToString(_drmHeard.value)).apply()
    }

    // ---- DRM schedule of the season (drm.org), bundled and refreshed weekly
    private val _drmSchedule = MutableStateFlow<List<app.littlesdr.data.DrmBroadcast>>(emptyList())
    val drmSchedule: StateFlow<List<app.littlesdr.data.DrmBroadcast>> = _drmSchedule.asStateFlow()

    private fun loadDrmSchedule() = viewModelScope.launch {
        _drmSchedule.value = app.littlesdr.data.DrmSchedule.load(getApplication())
        if (app.littlesdr.data.DrmSchedule.refresh(getApplication())) _drmSchedule.value = app.littlesdr.data.DrmSchedule.load(getApplication())
    }

    /** ⏮ ⏭ in DRM: the next station on air now (schedule) or received here, below / above the frequency */
    fun drmStep(dir: Int) {
        val f = state.value.vfoFrequency
        val now = java.time.ZonedDateTime.now(java.time.ZoneOffset.UTC)
        val onAir = _drmSchedule.value.filter { it.onAir(now) }.map { it.hz }
        val all = (onAir + _drmHeard.value.map { it.hz }).ifEmpty { app.littlesdr.engine.DRM_PRESETS.map { it.hz } }.distinct().sorted()
        if (all.isEmpty()) return
        val next = if (dir > 0) all.firstOrNull { it > f + 500 } ?: all.first() else all.lastOrNull { it < f - 500 } ?: all.last()
        tune(next)
    }

    private val _digital = MutableStateFlow(DigitalState())
    val digital: StateFlow<DigitalState> = _digital.asStateFlow()
    private val _slide = MutableStateFlow<androidx.compose.ui.graphics.ImageBitmap?>(null)
    val slide: StateFlow<androidx.compose.ui.graphics.ImageBitmap?> = _slide.asStateFlow()
    private val _lrpt = MutableStateFlow(LrptState())
    val lrpt: StateFlow<LrptState> = _lrpt.asStateFlow()
    private val _lrptImage = MutableStateFlow<androidx.compose.ui.graphics.ImageBitmap?>(null)
    val lrptImage: StateFlow<androidx.compose.ui.graphics.ImageBitmap?> = _lrptImage.asStateFlow()

    // ---- ADS-B: aircraft on the map, the one picked for details
    // ---- M17: who is talking to whom, who was heard
    private val _m17 = MutableStateFlow(M17State())
    val m17: StateFlow<M17State> = _m17.asStateFlow()

    // ---- VOR: the receiver's reading, the beacons of the world (bundled list)
    private val _vor = MutableStateFlow(VorState())
    val vor: StateFlow<VorState> = _vor.asStateFlow()
    private val _vorStations = MutableStateFlow<List<VorStation>>(emptyList())
    val vorStations: StateFlow<List<VorStation>> = _vorStations.asStateFlow()

    init {
        viewModelScope.launch { _vorStations.value = VorStations.load(getApplication()) }
    }

    private val _adsb = MutableStateFlow(AdsbState())
    val adsb: StateFlow<AdsbState> = _adsb.asStateFlow()
    private val _adsbSelected = MutableStateFlow<String?>(null)
    /** ICAO address of the aircraft shown in detail */
    val adsbSelected: StateFlow<String?> = _adsbSelected.asStateFlow()
    fun selectAircraft(icao: String?) {
        _adsbSelected.value = icao.takeIf { it != _adsbSelected.value }
        _airframe.value = null
        _airframePhoto.value = null
        val hex = _adsbSelected.value ?: return
        viewModelScope.launch {
            val a = app.littlesdr.data.FlightInfo.aircraft(hex)
            if (_adsbSelected.value != hex) return@launch
            _airframe.value = a
            _airframePhoto.value = a?.photoUrl?.let { app.littlesdr.data.FlightInfo.photo(it) }
        }
    }

    // Departure / arrival per flight number (online), the picked aircraft's airframe and photo
    private val _adsbRoutes = MutableStateFlow<Map<String, app.littlesdr.data.FlightRoute?>>(emptyMap())
    val adsbRoutes: StateFlow<Map<String, app.littlesdr.data.FlightRoute?>> = _adsbRoutes.asStateFlow()
    private val _airframe = MutableStateFlow<app.littlesdr.data.AircraftDetails?>(null)
    val airframe: StateFlow<app.littlesdr.data.AircraftDetails?> = _airframe.asStateFlow()
    private val _airframePhoto = MutableStateFlow<androidx.compose.ui.graphics.ImageBitmap?>(null)
    val airframePhoto: StateFlow<androidx.compose.ui.graphics.ImageBitmap?> = _airframePhoto.asStateFlow()
    private var routeJob: Job? = null

    /** Looks up the routes of the flights not asked yet, one after the other */
    private fun lookupRoutes(a: AdsbState) {
        if (routeJob?.isActive == true) return
        val pending = a.aircraft.map { it.callsign.trim() }.filter { it.length >= 3 && !app.littlesdr.data.FlightInfo.askedRoute(it.uppercase()) }.distinct()
        if (pending.isEmpty()) return
        routeJob = viewModelScope.launch {
            for (cs in pending) {
                val r = app.littlesdr.data.FlightInfo.route(cs)
                if (app.littlesdr.data.FlightInfo.askedRoute(cs.uppercase())) _adsbRoutes.value = _adsbRoutes.value + (cs to r)
            }
        }
    }
    fun clearAircraft() {
        Engine.adsbSet("clear", 0.0)
        _adsbSelected.value = null
        _adsb.value = _adsb.value.copy(aircraft = emptyList())
    }

    fun dabSelect(s: DabService) {
        _slide.value = null
        followSid = s.sid
        leaveFmBackup()
        Engine.dabSelect(s.sid)
    }

    // ---- DAB: multiplexes kept up to date, and service following (AF)

    /** Stations heard on each channel (SId -> name): to follow a station, and to find one by name */
    private val dabCatalog: MutableMap<String, Map<String, String>> =
        runCatching { kotlinx.serialization.json.Json.decodeFromString<Map<String, Map<String, String>>>(spacePrefs.getString("dab_catalog", "{}")!!) }
            .getOrDefault(emptyMap()).toMutableMap()
    /** SIds per channel, for following */
    private val dabServices: Map<String, Set<String>> get() = dabCatalog.mapValues { it.value.keys }

    /** One station known somewhere: its name, SId and channel */
    data class CatalogStation(val name: String, val sid: String, val channel: String)
    private val _catalog = MutableStateFlow(catalogList())
    /** Every station heard on every channel, by name, for the search */
    val catalog: StateFlow<List<CatalogStation>> = _catalog.asStateFlow()
    private fun catalogList() = dabCatalog.flatMap { (ch, m) -> m.map { (sid, n) -> CatalogStation(n, sid, ch) } }
        .sortedWith(compareBy({ it.name.lowercase() }, { it.channel }))

    /** A station found by name: its channel, then the station (the engine starts it there) */
    fun playCatalog(s: CatalogStation) {
        val ch = DAB_CHANNELS.firstOrNull { it.name == s.channel } ?: return
        _slide.value = null
        followSid = s.sid
        Engine.dabSelect(s.sid)
        tuneDab(ch.hz)
        if (!state.value.playing) togglePlay()
    }

    /** ⏮ ⏭: previous / next station of the multiplex, in name order */
    fun dabStep(dir: Int) {
        val list = _digital.value.services.filter { it.dabPlus }.sortedBy { it.label.lowercase() }
        if (list.isEmpty()) return
        val i = list.indexOfFirst { it.label == _digital.value.playing }
        val next = if (i < 0) (if (dir > 0) list.first() else list.last()) else list[(i + dir).mod(list.size)]
        dabSelect(next)
    }

    private val _dabAf = MutableStateFlow(spacePrefs.getBoolean("dab_af", true))
    /** Follow the station to another frequency when its multiplex is lost */
    val dabAf: StateFlow<Boolean> = _dabAf.asStateFlow()
    fun setDabAf(on: Boolean) {
        _dabAf.value = on
        spacePrefs.edit().putBoolean("dab_af", on).apply()
    }

    private var followSid: String? = null
    private var followJob: Job? = null
    /** The station played here: losing it starts following (not a channel the user just picked) */
    private var armed = false
    private var lostSince = 0L
    private var noSignalSince = 0L
    private var lastAf: List<Long> = emptyList()
    private var lastFm: List<Long> = emptyList()
    private var lastStation: String? = null
    /** ▶ pressed in DAB+ with no station chosen: once the multiplex lists its stations, play
     *  the last one listened to if it is there, else the first (a car radio's ▶) */
    private var dabAutoPick = false
    /** When the multiplex started listing stations (the list fills in over a few seconds) */
    private var autoPickListed = 0L

    /** FM fallback in progress: where on FM, and the DAB channel it came from */
    data class FmBackup(val fmHz: Double, val dabHz: Double, val sid: String, val station: String?)
    private val _fmBackup = MutableStateFlow<FmBackup?>(null)
    val fmBackup: StateFlow<FmBackup?> = _fmBackup.asStateFlow()
    private var nextDabTry = 0L

    /** Channel picked by the user: no following until a station plays there */
    fun tuneDab(hz: Double) {
        armed = false
        lostSince = 0
        leaveFmBackup()
        tune(hz)
    }

    /** Back to DAB from the FM fallback (the user picked a channel or a station) */
    private fun leaveFmBackup() {
        if (_fmBackup.value == null) return
        _fmBackup.value = null
        Engine.setMode(Mode.DAB)
        followSid?.let { Engine.dabSelect(it) }
    }

    private fun saveDab() {
        _catalog.value = catalogList()
        spacePrefs.edit()
            .putString("dab_found", _dabFound.value.entries.joinToString(";") { "${it.key}=${it.value}" })
            .putString("dab_catalog", kotlinx.serialization.json.Json.encodeToString(dabCatalog.toMap()))
            .apply()
    }

    /** Each poll in the DAB space: correct the multiplex list, and follow a lost station */
    private fun dabWatch(d: DigitalState) {
        if (scanJob?.isActive == true || followJob?.isActive == true) return
        val now = System.currentTimeMillis()
        val ch = app.littlesdr.engine.dabChannelAt(state.value.vfoFrequency)?.name
        if (d.synced && d.ensemble.isNotBlank() && ch != null) {
            // What is really here now (another country, another multiplex): the list follows
            noSignalSince = 0
            val names = d.services.associate { it.sid to it.label }
            if (_dabFound.value[ch] != d.ensemble || (names.isNotEmpty() && dabCatalog[ch] != names)) {
                _dabFound.value = _dabFound.value + (ch to d.ensemble)
                if (names.isNotEmpty()) dabCatalog[ch] = names
                saveDab()
            }
        } else if (!d.synced && ch != null && ch in _dabFound.value) {
            // Nothing here any more: an old entry (other region), out of the list after 10 s
            if (noSignalSince == 0L) noSignalSince = now
            else if (now - noSignalSince > 10_000) {
                _dabFound.value = _dabFound.value - ch
                dabCatalog.remove(ch)
                saveDab()
                noSignalSince = 0
            }
        }
        if (dabAutoPick && d.synced && d.playing == null) {
            val list = d.services.filter { it.dabPlus }
            if (list.isNotEmpty()) {
                if (autoPickListed == 0L) autoPickListed = now
                val last = spacePrefs.getString("dab_last_sid", null)
                val mine = list.firstOrNull { it.sid == last }
                // The last station may not be listed yet: wait for it up to 8 s, then the first
                if (mine != null || last == null || now - autoPickListed > 8_000) {
                    dabAutoPick = false
                    dabSelect(mine ?: list.minBy { it.label.lowercase() })
                    return
                }
            }
        }
        if (d.synced && d.playing != null) {
            dabAutoPick = false
            d.sid?.takeIf { it != spacePrefs.getString("dab_last_sid", null) }?.let { spacePrefs.edit().putString("dab_last_sid", it).apply() }
            armed = true
            followRounds = 0
            lostSince = 0
            d.sid?.let { followSid = it }
            lastStation = d.playing
            if (d.af.isNotEmpty()) lastAf = d.af
            if (d.fm.isNotEmpty()) lastFm = d.fm
            return
        }
        if (!armed || !_dabAf.value || followSid == null) return
        if (lostSince == 0L) lostSince = now
        else if (now - lostSince > 4_000) followJob = viewModelScope.launch { follow() }
    }

    /** The multiplex is gone: try the frequencies it announced for the station, then the
     *  channels where the station was heard before. The engine keeps the station asked for,
     *  so it starts by itself wherever its SId is found. */
    private var followRounds = 0
    private val _afSearching = MutableStateFlow(false)
    /** Station following at work (the channel changes by itself) */
    val afSearching: StateFlow<Boolean> = _afSearching.asStateFlow()

    private suspend fun follow() {
        _afSearching.value = true
        try {
            followRound()
        } finally {
            _afSearching.value = false
        }
    }

    private suspend fun followRound() {
        val sid = followSid ?: return
        val here = state.value.vfoFrequency
        val candidates = (lastAf.map { it.toDouble() } +
            dabServices.filter { sid in it.value }.keys.mapNotNull { n -> DAB_CHANNELS.firstOrNull { it.name == n }?.hz })
            .filter { kotlin.math.abs(it - here) > 1_000 }
            .distinct()
        for (hz in candidates) {
            tune(hz)
            repeat(12) {
                delay(500)
                val d = Engine.digital()
                if (d.synced && d.playing != null) {
                    val where = app.littlesdr.engine.dabChannelAt(hz)?.name ?: String.format(java.util.Locale.FRANCE, "%.3f MHz", hz / 1e6)
                    _error.value = "AF : « ${d.playing} » retrouvée sur $where"
                    lostSince = 0
                    return
                }
            }
        }
        // No DAB anywhere: the same programme on FM, if the multiplex announced it
        if (lastFm.isNotEmpty() && fmBackup(sid, here)) return
        // Nowhere for now: back where it was, try again in 20 s
        if (candidates.isNotEmpty()) tune(here)
        // Three rounds without the station: stop (it comes back when a station plays)
        followRounds++
        if (followRounds >= 3) {
            armed = false
            followRounds = 0
            _error.value = "AF : « ${lastStation ?: sid} » introuvable, suivi arrêté. Choisis une station pour le relancer."
        } else {
            lostSince = System.currentTimeMillis() + 16_000
        }
    }

    /** FM fallback: the announced FM frequencies, the one whose RDS PI is the SId first (the
     *  same programme for sure), else the strongest. False if nothing could be heard. */
    private suspend fun fmBackup(sid: String, dabHz: Double): Boolean {
        Engine.setMode(Mode.WFM)
        var best: Double? = null
        var bestDb = -200f
        for (hz in lastFm.map { it.toDouble() }) {
            tune(hz)
            delay(2_500)
            if (Engine.rds().pi.equals(sid, ignoreCase = true)) {
                best = hz
                break
            }
            if (signalDb.value > bestDb) {
                bestDb = signalDb.value
                best = hz
            }
        }
        if (best == null) {
            Engine.setMode(Mode.DAB)
            Engine.dabSelect(sid)
            tune(dabHz)
            return false
        }
        tune(best)
        _fmBackup.value = FmBackup(best, dabHz, sid, lastStation)
        nextDabTry = System.currentTimeMillis() + 60_000
        _error.value = "Repli FM : « ${lastStation ?: sid} » sur ${String.format(java.util.Locale.FRANCE, "%.1f MHz", best / 1e6)}"
        return true
    }

    /** On FM fallback: once a minute, look for the station on DAB again and go back if found */
    private suspend fun tryBackToDab() {
        val b = _fmBackup.value ?: return
        nextDabTry = System.currentTimeMillis() + 60_000
        Engine.setMode(Mode.DAB)
        Engine.dabSelect(b.sid)
        val tries = (listOf(b.dabHz) + lastAf.map { it.toDouble() } +
            dabServices.filter { b.sid in it.value }.keys.mapNotNull { n -> DAB_CHANNELS.firstOrNull { it.name == n }?.hz }).distinct()
        for (hz in tries.take(4)) {
            tune(hz)
            repeat(10) {
                delay(500)
                val d = Engine.digital()
                if (d.synced && d.playing != null) {
                    _fmBackup.value = null
                    lostSince = 0
                    _error.value = "Retour en DAB : « ${d.playing} »"
                    return
                }
            }
        }
        // Still nothing on DAB: back to FM
        Engine.setMode(Mode.WFM)
        tune(b.fmHz)
    }

    fun setLrptOqpsk(on: Boolean) = Engine.lrptSet("oqpsk", if (on) 1.0 else 0.0)

    fun saveLrpt() {
        viewModelScope.launch {
            val files = Engine.lrptSave()
            _error.value = if (files.isEmpty()) "Pas encore d'image à enregistrer" else "${files.size} image(s) enregistrée(s)"
        }
    }

    /** DAB channels where an ensemble was found by the last scan: channel -> ensemble name */
    private val _dabFound = MutableStateFlow(
        spacePrefs.getString("dab_found", "")!!.split(';').mapNotNull { e ->
            e.split('=', limit = 2).takeIf { it.size == 2 }?.let { it[0] to it[1] }
        }.toMap()
    )
    val dabFound: StateFlow<Map<String, String>> = _dabFound.asStateFlow()

    /** Scan progress (channel index, total), null when idle */
    private val _dabScan = MutableStateFlow<Pair<Int, Int>?>(null)
    val dabScan: StateFlow<Pair<Int, Int>?> = _dabScan.asStateFlow()
    private var scanJob: Job? = null

    /** Visits every band III channel and keeps those carrying an ensemble */
    fun scanDab() {
        if (scanJob?.isActive == true) {
            scanJob?.cancel()
            return
        }
        // A scan is not "losing the station": no following during it or after it
        followJob?.cancel()
        dabAutoPick = false
        armed = false
        lostSince = 0
        scanJob = viewModelScope.launch {
            if (!state.value.playing && !Engine.start()) {
                _error.value = "Impossible de démarrer la source pour la recherche"
                return@launch
            }
            val found = linkedMapOf<String, String>()
            try {
                for ((i, ch) in DAB_CHANNELS.withIndex()) {
                    _dabScan.value = i to DAB_CHANNELS.size
                    tune(ch.hz)
                    delay(1300)
                    var d = Engine.digital()
                    if (d.synced) {
                        // Synced: the ensemble name follows within a few seconds
                        repeat(10) {
                            if (d.ensemble.isNotBlank()) return@repeat
                            delay(400)
                            d = Engine.digital()
                        }
                        if (d.ensemble.isNotBlank()) {
                            found[ch.name] = d.ensemble
                            delay(1_500) // the service list follows the name
                            dabCatalog[ch.name] = Engine.digital().services.associate { it.sid to it.label }
                        }
                    }
                }
            } finally {
                _dabScan.value = null
                armed = false
                if (found.isNotEmpty()) {
                    // A scan replaces everything: no French multiplex left in Germany
                    _dabFound.value = found
                    dabCatalog.keys.retainAll(found.keys)
                    saveDab()
                    DAB_CHANNELS.firstOrNull { it.name == found.keys.first() }?.let { tune(it.hz) }
                }
            }
            if (found.isEmpty()) _error.value = "Aucun multiplex DAB trouvé"
        }
    }

    // After the fields above: init blocks run in declaration order
    init {
        loadDrmSchedule()
        viewModelScope.launch { pollSpaces() }
        // The engine restores its last mode: bring the interface to the space that owns it
        // (e.g. DRM saved from the old shared DAB+ / DRM space)
        viewModelScope.launch {
            val mode = state.first { it.mode != null }.mode ?: return@launch
            if (!_space.value.accepts(mode)) {
                AppSpace.entries.firstOrNull { it.accepts(mode) }?.let {
                    _space.value = it
                    spacePrefs.edit().putInt("space", it.ordinal).apply()
                }
            }
        }
    }

    private suspend fun pollSpaces() {
        var lastSlide = 0L
        var lastPackets = -1L
        var lastImage = 0L
        while (currentCoroutineContext().isActive) {
            val sp = _space.value
            if (Engine.ready.value && state.value.playing) {
                when (sp) {
                    AppSpace.DAB, AppSpace.DRM -> {
                        val fm = _fmBackup.value
                        if (sp == AppSpace.DAB && fm != null) {
                            // FM fallback: the card shows the station and its RDS text
                            val r = Engine.rds()
                            _digital.value = DigitalState(
                                kind = "dab", synced = true, playing = fm.station ?: r.ps.ifBlank { null },
                                text = r.rt, sid = fm.sid,
                                ensemble = "FM ${String.format(java.util.Locale.FRANCE, "%.1f", fm.fmHz / 1e6)} MHz (repli)",
                            )
                            if (System.currentTimeMillis() > nextDabTry && followJob?.isActive != true) {
                                followJob = viewModelScope.launch { tryBackToDab() }
                            }
                            delay(700)
                            continue
                        }
                        val d = Engine.digital()
                        _digital.value = d
                        if (sp == AppSpace.DAB) dabWatch(d)
                        if (sp == AppSpace.DRM) drmWatch(d)
                        if (d.slide != lastSlide) {
                            lastSlide = d.slide
                            _slide.value = if (d.slide == 0L) null else Engine.dabSlide().let { b ->
                                // A station logo among the slides: kept for when none is online
                                if (sp == AppSpace.DAB) app.littlesdr.data.StationLogos.offerSlide(d.playing, b, d.slideName, d.text)
                                kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) {
                                    android.graphics.BitmapFactory.decodeByteArray(b, 0, b.size)?.asImageBitmap()
                                }
                            }
                        }
                    }
                    AppSpace.LRPT -> {
                        val l = Engine.lrpt()
                        _lrpt.value = l
                        val now = System.currentTimeMillis()
                        if (l.packets != lastPackets && now - lastImage > 3_000) {
                            lastPackets = l.packets
                            lastImage = now
                            val px = Engine.lrptImage()
                            _lrptImage.value = kotlinx.coroutines.withContext(kotlinx.coroutines.Dispatchers.Default) {
                                val w = px.getOrElse(0) { 0 }
                                val h = px.getOrElse(1) { 0 }
                                if (w <= 0 || h <= 0) null
                                else android.graphics.Bitmap.createBitmap(px, 2, w, w, h, android.graphics.Bitmap.Config.ARGB_8888).asImageBitmap()
                            }
                        }
                    }
                    AppSpace.VOR -> _vor.value = Engine.vor()
                    AppSpace.FM -> fmWatch()
                    AppSpace.ADSB -> {
                        val a = Engine.adsb()
                        _adsb.value = a
                        lookupRoutes(a)
                        // The picked aircraft went out of range: back to the list
                        if (_adsbSelected.value != null && a.aircraft.none { it.icao == _adsbSelected.value }) _adsbSelected.value = null
                    }
                    AppSpace.SDR -> if (state.value.mode == Mode.M17) _m17.value = Engine.m17()
                }
            }
            delay(if (sp == AppSpace.SDR && state.value.mode != Mode.M17) 1000 else 500)
        }
    }

    // ------------------------------------------------------------------ FM broadcast

    private fun saveFmStations(list: List<FmStation>) {
        _fmStations.value = list.sortedBy { it.hz }
        fmPrefs.edit().putString("stations", _fmStations.value.joinToString(";") { "${it.hz}|${it.name.orEmpty()}" }).apply()
    }

    /** Every half second in the FM space: stations standing out join the list, the RDS name
     *  heard twice running names the tuned one, the frequency is remembered */
    private suspend fun fmWatch() {
        val f = state.value.vfoFrequency
        if (f in FM_BAND) fmPrefs.edit().putLong("freq", f.toRawBits()).apply()
        if (_fmScan.value != null) return
        val list = _fmStations.value.toMutableList()
        var changed = false
        for (hz in Engine.fmStations()) {
            if (list.none { kotlin.math.abs(it.hz - hz) < 50e3 }) {
                list += FmStation(hz, null)
                changed = true
            }
        }
        val ps = _rds.value.ps.trim()
        if (ps.isNotEmpty() && ps == fmLastPs) {
            val ch = kotlin.math.round(f / 100e3) * 100e3
            val i = list.indexOfFirst { kotlin.math.abs(it.hz - ch) < 50e3 }
            if (i < 0) { list += FmStation(ch, ps); changed = true }
            else if (list[i].name != ps) { list[i] = list[i].copy(name = ps); changed = true }
        }
        fmLastPs = ps
        if (changed) saveFmStations(list)
    }

    /** ±0.1 MHz on the 100 kHz grid */
    fun fmNudge(dir: Int) {
        val f = kotlin.math.round(state.value.vfoFrequency / 100e3) * 100e3 + dir * 100e3
        tune(f.coerceIn(FM_BAND.start, FM_BAND.endInclusive))
    }

    /**
     * Seek: the next station standing out in the band shown, else the next page of the band
     * (wrapping at its ends), until one is found or the whole band was gone through.
     */
    fun fmSeek(dir: Int) {
        fmJob?.cancel()
        fmJob = viewModelScope.launch {
            // At most the whole band, page by page, and round again to where it started
            val page = maxOf(state.value.sampleRate * 0.9, 100e3)
            repeat(((FM_BAND.endInclusive - FM_BAND.start) / page).toInt() + 2) {
                val here = state.value.vfoFrequency
                val seen = Engine.fmStations()
                val next = if (dir > 0) seen.filter { it > here + 50e3 }.minOrNull() else seen.filter { it < here - 50e3 }.maxOrNull()
                if (next != null) {
                    tune(next)
                    return@launch
                }
                val s = state.value
                val edge = s.centerFrequency + dir * s.sampleRate * 0.45
                var target = kotlin.math.round((edge + dir * 100e3) / 100e3) * 100e3
                if (target > FM_BAND.endInclusive) target = FM_BAND.start
                if (target < FM_BAND.start) target = FM_BAND.endInclusive
                tune(target)
                delay(700)
            }
        }
    }

    /** Scans the band page by page: the stations found replace the list (names kept) */
    fun fmScan() {
        if (!state.value.playing) return
        fmJob?.cancel()
        fmJob = viewModelScope.launch {
            val back = state.value.vfoFrequency
            val names = _fmStations.value.associate { kotlin.math.round(it.hz / 100e3).toLong() to it.name }
            val found = sortedSetOf<Long>()
            try {
                _fmScan.value = 0f
                // A tuner (TEF6686) scans the band itself, in a few seconds
                if (Engine.bandScan()) {
                    val t0 = System.currentTimeMillis()
                    while (isActive && Engine.bandScanning() && System.currentTimeMillis() - t0 < 20_000) {
                        _fmScan.value = ((System.currentTimeMillis() - t0) / 5_000f).coerceAtMost(0.95f)
                        delay(200)
                    }
                    delay(400)
                    Engine.fmStations().forEach { found += kotlin.math.round(it / 100e3).toLong() }
                    if (found.isNotEmpty()) saveFmStations(found.map { FmStation(it * 100e3, names[it]) })
                    return@launch
                }
                tune(FM_BAND.start + 100e3)
                delay(900)
                while (isActive) {
                    val s = state.value
                    Engine.fmStations().forEach { found += kotlin.math.round(it / 100e3).toLong() }
                    val top = s.centerFrequency + s.sampleRate * 0.45
                    _fmScan.value = ((top - FM_BAND.start) / (FM_BAND.endInclusive - FM_BAND.start)).toFloat().coerceIn(0f, 1f)
                    if (top >= FM_BAND.endInclusive || s.sampleRate <= 0) break
                    // Just past what is shown: the receiver turns a page
                    tune(minOf(top + 100e3, FM_BAND.endInclusive))
                    delay(700)
                }
                if (found.isNotEmpty()) saveFmStations(found.map { FmStation(it * 100e3, names[it]) })
            } finally {
                _fmScan.value = null
                tune(back)
            }
        }
    }

    fun stepFor(mode: Mode?): Double = mode?.let { _steps.value[it] ?: it.defaultStep } ?: 1000.0
    fun setStep(mode: Mode, step: Double) { _steps.value = _steps.value + (mode to step) }

    // ------------------------------------------------------------------ playback
    /** Set when the user stops: any other end of reception is the source giving up */
    private var userStopped = false

    fun togglePlay() {
        viewModelScope.launch {
            if (state.value.playing) {
                userStopped = true
                // Stop means stop: no scan or station following carries on behind
                scanJob?.cancel()
                followJob?.cancel()
                fmJob?.cancel()
                armed = false
                dabAutoPick = false
                Engine.stop()
            } else {
                if (Engine.start()) {
                    if (_space.value == AppSpace.DAB && _fmBackup.value == null) {
                        dabAutoPick = true
                        autoPickListed = 0L
                    }
                    RadioService.start(getApplication())
                } else {
                    _error.value = "Impossible de démarrer « ${selectedSource.value} ». Vérifie les réglages de la source."
                }
            }
        }
    }

    fun clearError() { _error.value = null }

    // ------------------------------------------------------------------ tuning
    fun tune(hz: Double) = Engine.tune(hz.coerceIn(1.0, 7.25e9))
    fun tuneBy(deltaHz: Double) = tune(state.value.vfoFrequency + deltaHz)
    fun step(direction: Int) {
        val s = stepFor(state.value.mode)
        tune(snap(state.value.vfoFrequency, s) + direction * s)
    }

    fun setMode(m: Mode) = Engine.setMode(m)
    fun setBandwidth(hz: Float) = Engine.setBandwidth(hz)
    fun setSquelch(enabled: Boolean, level: Float) = Engine.setSquelch(enabled, level)
    fun setVolume(v: Float) = Engine.setVolume(v)

    fun setView(bandwidth: Double, offset: Double) {
        val sr = state.value.sampleRate
        if (sr <= 0) return
        // Zoomed out past the whole span of a server spectrum (KiwiSDR, SpyServer): ask it for
        // the next wider step right away. A pinch grows the view a few % per event from a view
        // capped at the span, so waiting for a bigger overshoot never came: zoomed in, the view
        // stayed locked on the narrower step.
        if (state.value.serverSpectrum && bandwidth > sr * 1.01) Engine.setView(bandwidth, offset)
        val bw = bandwidth.coerceIn(minOf(2_000.0, sr), sr)
        val maxOff = (sr - bw) / 2
        // Zoom and pan go anywhere in the band, the tuned frequency in view or not: the view
        // only comes back to it when it moves (followVfo)
        val off = offset.coerceIn(-maxOff, maxOff)
        val v = ViewState(bw, off)
        if (v != _view.value) {
            _view.value = v
            Engine.setView(v.bandwidth, v.offset)
        }
    }

    /** "Whole band": the full span, or in DRM / LRPT the band that matters */
    fun resetZoom() {
        val v = _view.value
        val sr = state.value.sampleRate
        // Already showing everything: ask a server spectrum (KiwiSDR) for its whole band
        if (sr > 0 && v.bandwidth >= sr * 0.999 && kotlin.math.abs(v.offset) < 1.0) Engine.setView(sr * 64, 0.0)
        defaultView()
    }

    /**
     * The band worth showing: in DRM the broadcast band of the frequency, in LRPT the weather
     * satellites' 137 - 138 MHz; elsewhere (or outside a band) none: the full span
     */
    private fun focusBand(sp: AppSpace, hz: Double): Pair<Double, Double>? = when (sp) {
        AppSpace.DRM -> hfBandAt(hz)?.let { it.lo to it.hi }
        AppSpace.LRPT -> 137.0e6 to 138.0e6
        AppSpace.VOR -> 108.0e6 to 118.0e6
        AppSpace.FM -> FM_BAND.start to FM_BAND.endInclusive
        else -> null
    }

    private fun defaultView() {
        val s = state.value
        // Only a band the receiver sees (tuned elsewhere, or a band wider than the span: all of it)
        val band = focusBand(_space.value, s.vfoFrequency)?.takeIf { (lo, hi) ->
            val half = s.sampleRate / 2
            lo < s.centerFrequency + half && hi > s.centerFrequency - half
        }
        if (band == null) {
            setView(s.sampleRate, 0.0)
        } else {
            // The band with a little room on both sides (setView keeps it within the span)
            val (lo, hi) = band
            val margin = (hi - lo) * 0.08
            setView(hi - lo + 2 * margin, (lo + hi) / 2 - s.centerFrequency)
        }
    }

    private var lastVfoHz = Double.NaN
    /** When the tuned frequency last moved: a band that moves soon after is the receiver
     *  following it (a page turned), later it is the user's zoom or a server's step */
    private var lastVfoMoveAt = 0L

    private fun followVfo() {
        val v = _view.value
        val s = state.value
        // Told by the frequency itself, not the offset: the offset also jumps when the
        // receiver's band turns a page
        val moved = if (lastVfoHz.isNaN()) 0.0 else s.vfoFrequency - lastVfoHz
        lastVfoHz = s.vfoFrequency
        if (moved != 0.0) lastVfoMoveAt = System.currentTimeMillis()
        if (v.bandwidth <= 0) return
        val margin = v.bandwidth * 0.05
        val lo = v.offset - v.bandwidth / 2 + margin
        val hi = v.offset + v.bandwidth / 2 - margin
        if (s.vfoOffset in lo..hi) return
        when {
            // A jump (typed frequency, preset, memory): centred on it
            kotlin.math.abs(moved) > v.bandwidth / 2 -> setView(v.bandwidth, s.vfoOffset)
            // Stepping up / down past the edge: the next page, the VFO at its near side
            moved > 0 -> setView(v.bandwidth, s.vfoOffset + v.bandwidth / 2 - margin)
            moved < 0 -> setView(v.bandwidth, s.vfoOffset - v.bandwidth / 2 + margin)
            // The band moved under a still VFO: right after tuning, the receiver turning a page
            // (bring it back in); otherwise the user looks elsewhere: leave the view alone
            System.currentTimeMillis() - lastVfoMoveAt > 1500 -> Unit
            s.vfoOffset < lo -> setView(v.bandwidth, s.vfoOffset + v.bandwidth / 2 - margin)
            else -> setView(v.bandwidth, s.vfoOffset - v.bandwidth / 2 + margin)
        }
    }

    // ------------------------------------------------------------------ display
    fun setDisplay(s: DisplaySettings) = viewModelScope.launch { store.setDisplay(s) }
    fun setAppearance(a: Appearance) = viewModelScope.launch { store.setAppearance(a) }

    private val _locating = MutableStateFlow(false)
    val locating: StateFlow<Boolean> = _locating.asStateFlow()

    fun setAutoLocator(on: Boolean) = viewModelScope.launch {
        store.setOperator(data.value.operator.copy(autoLocator = on))
        if (on) updateLocatorFromPosition()
    }

    /** Sets the operator locator from the phone's position (if allowed and available). */
    fun updateLocatorFromPosition() = viewModelScope.launch {
        val ctx = getApplication<Application>()
        if (!PhoneLocation.hasPermission(ctx)) return@launch
        _locating.value = true
        val loc = PhoneLocation.current(ctx)
        _locating.value = false
        if (loc == null) {
            _error.value = "Position indisponible : active la localisation du téléphone."
            return@launch
        }
        setOptionString("operator.location", Maidenhead.fromLatLon(loc.latitude, loc.longitude))
    }

    fun setOptionString(key: String, value: String) = viewModelScope.launch { _advanced.value = Engine.setOptionString(key, value) }

    // ------------------------------------------------------------------ FT8 / FT4
    /** Poll decodes while the FT8 screen is visible. */
    fun watchFt8(visible: Boolean) {
        ft8Poller?.cancel()
        if (!visible) return
        ft8Poller = viewModelScope.launch {
            while (isActive) {
                if (Engine.ready.value) {
                    _ft8.value = Engine.ft8()
                    _ft8Traffic.value = buildTraffic(_ft8.value)
                }
                delay(1500)
            }
        }
    }

    /** Stations (with a position) and recent transmissions, for the FT8 map. */
    private suspend fun buildTraffic(s: Ft8State): Ft8Traffic {
        data class Seen(var time: Long, var cq: Boolean, var snr: Double, var heard: Boolean)
        val seen = LinkedHashMap<String, Seen>()
        val links = ArrayList<Ft8Link>()
        val newest = s.results.maxOfOrNull { it.time } ?: 0L
        for (r in s.results) { // newest first
            val m = Ft8Message.parse(r.message) ?: continue
            m.grid?.let { gridCache.putIfAbsent(m.sender, it) }
            seen.getOrPut(m.sender) { Seen(r.time, m.recipient == null, r.snr, true) }.heard = true
            m.recipient?.let { to ->
                seen.getOrPut(to) { Seen(r.time, false, Double.NaN, false) }
                if (newest - r.time <= 120_000) links += Ft8Link(m.sender, to, r.time)
            }
        }
        // Country positions for stations without a locator (one native call for all unknowns)
        val unknown = seen.keys.filter { it !in gridCache && it !in countryCache }
        if (unknown.isNotEmpty()) {
            val ll = Engine.call { NativeBridge.ctyLatLon(unknown.toTypedArray()) }
            unknown.forEachIndexed { i, c ->
                val lat = ll[2 * i]
                val lon = ll[2 * i + 1]
                countryCache[c] = if (lat.isNaN()) null else GeoPoint(lat, lon)
            }
        }
        val stations = seen.mapNotNull { (call, v) ->
            val grid = gridCache[call]?.let { Maidenhead.toLatLon(it) }
            val pos = grid ?: countryCache[call] ?: return@mapNotNull null
            Ft8Station(call, pos, grid != null, v.time, v.cq, v.snr, v.heard)
        }
        return Ft8Traffic(stations, links)
    }

    fun ft8Set(key: String, value: Boolean) = viewModelScope.launch { _ft8.value = Engine.ft8Set(key, if (value) 1.0 else 0.0) }
    fun ft8Clear() = viewModelScope.launch { _ft8.value = Engine.ft8Set("clear", 1.0) }

    /**
     * Tune the receiver on an FT8/FT4 channel: USB with the VFO on the dial frequency (the
     * engine's USB passband starts at the VFO), so you can also listen.
     */
    fun tuneDigital(dialHz: Long) {
        Engine.setMode(Mode.USB)
        tune(dialHz.toDouble())
    }

    fun refreshAdvanced() = viewModelScope.launch { if (Engine.ready.value) _advanced.value = Engine.options() }
    fun setOption(key: String, value: Double) = viewModelScope.launch { _advanced.value = Engine.setOption(key, value) }
    fun setOption(key: String, value: Boolean) = setOption(key, if (value) 1.0 else 0.0)

    /** Audio outputs for the picker: id 0 = automatic (system route). */
    fun audioOutputs(): List<Pair<Int, String>> {
        val am = getApplication<Application>().getSystemService(android.media.AudioManager::class.java)
        val devices = am.getDevices(android.media.AudioManager.GET_DEVICES_OUTPUTS)
            .filter { it.isSink }
            .map { d ->
                val type = when (d.type) {
                    android.media.AudioDeviceInfo.TYPE_BUILTIN_SPEAKER -> "Haut-parleur"
                    android.media.AudioDeviceInfo.TYPE_BUILTIN_EARPIECE -> "Écouteur interne"
                    android.media.AudioDeviceInfo.TYPE_WIRED_HEADSET, android.media.AudioDeviceInfo.TYPE_WIRED_HEADPHONES -> "Casque filaire"
                    android.media.AudioDeviceInfo.TYPE_BLUETOOTH_A2DP, android.media.AudioDeviceInfo.TYPE_BLE_HEADSET,
                    android.media.AudioDeviceInfo.TYPE_BLE_SPEAKER -> "Bluetooth"
                    android.media.AudioDeviceInfo.TYPE_USB_HEADSET, android.media.AudioDeviceInfo.TYPE_USB_DEVICE -> "USB"
                    android.media.AudioDeviceInfo.TYPE_HDMI -> "HDMI"
                    else -> null
                } ?: return@map null
                val name = d.productName?.toString()?.takeIf { it.isNotBlank() && type != "Haut-parleur" && type != "Écouteur interne" }
                d.id to (if (name != null) "$type · $name" else type)
            }
            .filterNotNull()
            .distinctBy { it.second }
        return listOf(0 to "Automatique (système)") + devices
    }
    fun setAutoBandwidth(on: Boolean) = viewModelScope.launch { store.setRadio(data.value.radio.copy(autoBandwidth = on)) }

    fun setDisplayColors(fill: Int, line: Int, background: Int) {
        displayColors = Triple(fill, line, background)
        applyDisplay(data.value.display)
    }

    private fun applyDisplay(d: DisplaySettings) {
        val density = getApplication<Application>().resources.displayMetrics.density
        app.littlesdr.engine.NativeBridge.setDisplay(
            d.dbMin, d.dbMax, d.spectrumFraction,
            displayColors.first, displayColors.second, displayColors.third, 1.5f * density, d.palette,
        )
    }

    // ------------------------------------------------------------------ sources
    fun selectSource(name: String) = viewModelScope.launch {
        Engine.selectSource(name)
        _sourceMenu.value = Engine.sourceMenu()
    }

    fun sourceAction(a: SmAction) = viewModelScope.launch { _sourceMenu.value = Engine.sourceMenu(a) }

    // ---- Morse decoder (TinyCW), polled while its tab is shown
    private val _cw = MutableStateFlow(CwState())
    val cw: StateFlow<CwState> = _cw.asStateFlow()
    private var cwPoller: Job? = null

    // ---- RTTY decoder (settings remembered, sent again each time it is switched on)
    private val _rtty = MutableStateFlow(RttyState())
    val rtty: StateFlow<RttyState> = _rtty.asStateFlow()
    private var rttyPoller: Job? = null
    private val rttyPrefs = app.getSharedPreferences("rtty", android.content.Context.MODE_PRIVATE)

    fun watchRtty(open: Boolean) {
        rttyPoller?.cancel()
        if (!open) return
        rttyPoller = viewModelScope.launch {
            while (isActive) {
                if (Engine.ready.value) _rtty.value = Engine.rtty()
                delay(if (_rtty.value.enabled) 400 else 1500)
            }
        }
    }

    /** "enabled", "clear", or a setting (baud, shift, center, rev, ita2, sql) */
    fun setRtty(key: String, value: Double) = viewModelScope.launch {
        if (!Engine.ready.value) return@launch
        if (key == "enabled" && value != 0.0) {
            for (k in listOf("baud", "shift", "center", "rev", "ita2", "sql")) {
                if (rttyPrefs.contains(k)) Engine.rttySet(k, Double.fromBits(rttyPrefs.getLong(k, 0L)))
            }
        } else if (key != "enabled" && key != "clear") {
            rttyPrefs.edit().putLong(key, value.toRawBits()).apply()
        }
        _rtty.value = Engine.rttySet(key, value)
    }

    fun watchCw(open: Boolean) {
        cwPoller?.cancel()
        if (!open) return
        cwPoller = viewModelScope.launch {
            while (isActive) {
                if (Engine.ready.value) _cw.value = Engine.cw()
                delay(if (_cw.value.enabled) 400 else 1500)
            }
        }
    }

    fun setCwEnabled(on: Boolean) = viewModelScope.launch {
        if (Engine.ready.value) _cw.value = Engine.cwSet("enabled", if (on) 1.0 else 0.0)
    }

    /** Listen to a decoded signal: CW mode on its frequency. */
    fun tuneCw(freqHz: Double) {
        if (state.value.mode != Mode.CW) setMode(Mode.CW)
        tune(freqHz)
    }

    // ---- Recorder (audio / baseband WAV into the app's storage), polled while its tab is shown
    private val _rec = MutableStateFlow(RecorderState())
    val rec: StateFlow<RecorderState> = _rec.asStateFlow()
    private val _recordings = MutableStateFlow<List<File>>(emptyList())
    val recordings: StateFlow<List<File>> = _recordings.asStateFlow()
    private var recPoller: Job? = null
    private var recPath = ""

    // Documents/LittleSDR/Audio or .../Baseband, following the recording mode
    private fun recDir(audio: Boolean) = Storage.dir(getApplication(), if (audio) Storage.AUDIO else Storage.BASEBAND)

    private suspend fun ensureRecPath(audio: Boolean = _rec.value.audio) {
        val p = recDir(audio).path
        if (p != recPath) {
            Engine.recorderPath(p)
            recPath = p
        }
    }

    fun watchRecorder(open: Boolean) {
        recPoller?.cancel()
        if (!open) return
        refreshRecordings()
        recPoller = viewModelScope.launch {
            while (isActive) {
                if (Engine.ready.value) {
                    ensureRecPath()
                    _rec.value = Engine.recorder()
                }
                delay(if (_rec.value.recording || _rec.value.audio) 250 else 1000)
            }
        }
    }

    fun setRecorder(key: String, value: Double) = viewModelScope.launch {
        if (!Engine.ready.value) return@launch
        val file = _rec.value.file
        if (key == "start") ensureRecPath(Engine.recorder().audio)
        _rec.value = Engine.recorderSet(key, value)
        if (key == "stop" && file.isNotEmpty()) Storage.scan(getApplication(), File(file))
        if (key == "stop" || key == "start") refreshRecordings()
    }

    /** Where the files go, as the user sees it in a file manager ("Documents/LittleSDR"). */
    fun storageLabel(): String = Storage.root(getApplication()).path
        .removePrefix(android.os.Environment.getExternalStorageDirectory().path).trimStart('/')

    // ---- IQ files to play: imported ones (copied into Documents/LittleSDR/IQ under their own
    // name, which tells the frequency) and the baseband recordings
    private val _iqFiles = MutableStateFlow<List<File>>(emptyList())
    val iqFiles: StateFlow<List<File>> = _iqFiles.asStateFlow()
    private val _iqImport = MutableStateFlow<String?>(null)
    /** Name of the file being imported, null when none */
    val iqImport: StateFlow<String?> = _iqImport.asStateFlow()

    fun refreshIqFiles() = viewModelScope.launch {
        _iqFiles.value = withContext(Dispatchers.IO) {
            listOf(Storage.dir(getApplication(), "IQ"), recDir(false))
                .flatMap { d -> d.listFiles { f -> f.extension.equals("wav", ignoreCase = true) }.orEmpty().toList() }
                .sortedByDescending { it.lastModified() }
        }
    }

    fun pickIqFile(f: File) = sourceAction(app.littlesdr.engine.SmGui.text("file_path", f.path))

    /** Copies a file chosen in the system picker, then plays it from there */
    fun importIq(uri: android.net.Uri) = viewModelScope.launch {
        val ctx = getApplication<Application>()
        val name = withContext(Dispatchers.IO) {
            ctx.contentResolver.query(uri, arrayOf(android.provider.OpenableColumns.DISPLAY_NAME), null, null, null)?.use { c ->
                if (c.moveToFirst()) c.getString(0) else null
            }
        } ?: "iq-${System.currentTimeMillis()}.wav"
        _iqImport.value = name
        val dest = File(Storage.dir(ctx, "IQ"), name.replace('/', '_'))
        val ok = withContext(Dispatchers.IO) {
            runCatching {
                ctx.contentResolver.openInputStream(uri)!!.use { input -> dest.outputStream().use { input.copyTo(it, 1 shl 20) } }
                true
            }.getOrDefault(false)
        }
        _iqImport.value = null
        if (!ok) {
            dest.delete()
            _error.value = "Impossible de lire « $name »"
            return@launch
        }
        Storage.scan(ctx, dest)
        refreshIqFiles()
        pickIqFile(dest)
    }

    fun refreshRecordings() = viewModelScope.launch {
        _recordings.value = withContext(Dispatchers.IO) {
            listOf(recDir(true), recDir(false))
                .flatMap { d -> d.listFiles { f -> f.extension == "wav" }.orEmpty().toList() }
                .sortedByDescending { it.name }
        }
    }

    // ---- SSTV: polled while the decoder is on (tab shown or not), finished images saved as PNG
    private val _sstv = MutableStateFlow(SstvState())
    val sstv: StateFlow<SstvState> = _sstv.asStateFlow()
    private val _sstvImage = MutableStateFlow<Bitmap?>(null)
    val sstvImage: StateFlow<Bitmap?> = _sstvImage.asStateFlow()
    private val _sstvGallery = MutableStateFlow<List<File>>(emptyList())
    val sstvGallery: StateFlow<List<File>> = _sstvGallery.asStateFlow()
    private var sstvPoller: Job? = null
    private val sstvDir: File get() = Storage.dir(getApplication(), Storage.SSTV) // Documents/LittleSDR/SSTV

    // After the SSTV state above (the engine may be ready already: no suspension, so this runs
    // during construction). The SSTV decoder outlives the ViewModel (engine kept by the
    // service): pick it up again
    init {
        viewModelScope.launch {
            Engine.ready.first { it }
            val s = Engine.sstv()
            _sstv.value = s
            if (s.enabled && sstvPoller == null) sstvPoller = viewModelScope.launch { pollSstv() }
        }
    }

    fun setSstvEnabled(on: Boolean) = viewModelScope.launch {
        if (!Engine.ready.value) return@launch
        _sstv.value = Engine.sstvSet("enabled", if (on) 1.0 else 0.0)
        sstvPoller?.cancel()
        sstvPoller = null
        if (on) sstvPoller = viewModelScope.launch { pollSstv() }
    }

    fun sstvStartManual(modeIndex: Int) = viewModelScope.launch { _sstv.value = Engine.sstvSet("start", modeIndex.toDouble()) }
    fun sstvFinish() = viewModelScope.launch { _sstv.value = Engine.sstvSet("stop", 0.0) }

    private suspend fun pollSstv() {
        var seenVersion = -1L
        var seenFinished = Engine.sstv().finished // images finished before this session are not saved again
        while (true) {
            val s = Engine.sstv()
            if (s.finished != seenFinished) {
                seenFinished = s.finished
                saveSstv(s)
            }
            if (s.version != seenVersion && s.width > 0) {
                seenVersion = s.version
                _sstvImage.value = toBitmap(Engine.sstvImage(0))
            }
            _sstv.value = s
            delay(if (s.receiving) 400 else 1000)
        }
    }

    private fun toBitmap(a: IntArray): Bitmap? {
        if (a.size < 2) return null
        val w = a[0]
        val h = a[1]
        if (w <= 0 || h <= 0 || a.size < 2 + w * h) return null
        return Bitmap.createBitmap(a, 2, w, w, h, Bitmap.Config.ARGB_8888)
    }

    private suspend fun saveSstv(s: SstvState) {
        val full = toBitmap(Engine.sstvImage(1)) ?: return
        val rows = s.finishedRows.coerceIn(1, full.height)
        val bmp = if (rows < full.height) Bitmap.createBitmap(full, 0, 0, full.width, rows) else full
        val stamp = SimpleDateFormat("yyyy-MM-dd_HH-mm-ss", Locale.ROOT).format(Date())
        val mhz = String.format(Locale.ROOT, "%.3fMHz", state.value.vfoFrequency / 1e6)
        val saved = runCatching {
            val file = File(sstvDir, "${stamp}_${s.finishedMode.replace(' ', '-')}_$mhz.png")
            withContext(Dispatchers.IO) { file.outputStream().use { bmp.compress(Bitmap.CompressFormat.PNG, 100, it) } }
            file
        }
        saved.onSuccess { Storage.scan(getApplication(), it) }
            .onFailure { _error.value = "Image SSTV non enregistrée : ${it.message}" }
        refreshSstvGallery()
    }

    fun refreshSstvGallery() = viewModelScope.launch {
        _sstvGallery.value = withContext(Dispatchers.IO) {
            sstvDir.listFiles { f -> f.extension == "png" }?.sortedByDescending { it.name }.orEmpty()
        }
    }

    fun deleteFile(f: File, refresh: () -> Unit) = viewModelScope.launch {
        withContext(Dispatchers.IO) { f.delete() }
        refresh()
    }

    // ---- KiwiSDR server picker
    private val kiwiDirectory = KiwiDirectory(app)
    private val _kiwiServers = MutableStateFlow<List<KiwiServer>>(emptyList())
    val kiwiServers: StateFlow<List<KiwiServer>> = _kiwiServers.asStateFlow()
    private val _kiwiLoading = MutableStateFlow(false)
    val kiwiLoading: StateFlow<Boolean> = _kiwiLoading.asStateFlow()

    /** Operator position (locator from the settings), to sort receivers by distance. */
    fun operatorPosition(): GeoPoint? = Maidenhead.toLatLon(_advanced.value.operator.location)

    /** Where the antenna is: the network receiver's position when known, else the operator's. */
    fun receiverPosition(): GeoPoint? = _remotePosition.value ?: operatorPosition()

    fun loadKiwiServers(force: Boolean = false) = viewModelScope.launch {
        _kiwiLoading.value = true
        _kiwiServers.value = kiwiDirectory.load(force)
        _kiwiLoading.value = false
        if (_kiwiServers.value.isEmpty()) _error.value = "Liste des KiwiSDR indisponible (connexion internet ?)"
    }

    private var kiwiJob: Job? = null

    /** KiwiSDR servers that turned the app away (their application slots taken): marked in the picker */
    private val kiwiPrefs = app.getSharedPreferences("kiwi", android.content.Context.MODE_PRIVATE)
    private val _kiwiRefused = MutableStateFlow(kiwiPrefs.getStringSet("refused", emptySet())!!.toSet())
    val kiwiRefused: StateFlow<Set<String>> = _kiwiRefused.asStateFlow()

    private fun currentKiwiSite(): String? =
        _sourceMenu.value.filterIsInstance<SmWidget.InputText>().firstOrNull { it.id == "kiwi_site" }?.value?.takeIf { it.isNotBlank() }

    private fun markKiwi(site: String, refused: Boolean) {
        val now = if (refused) _kiwiRefused.value + site else _kiwiRefused.value - site
        if (now == _kiwiRefused.value) return
        _kiwiRefused.value = now
        kiwiPrefs.edit().putStringSet("refused", now).apply()
    }

    init {
        // Reception that ends without the user stopping it: say why (server refusal, unplugged),
        // and remember KiwiSDR servers that turn applications away. A server that then plays
        // for 30 s is cleared again.
        viewModelScope.launch {
            var was = false
            var cleared: Job? = null
            state.map { it.playing }.distinctUntilChanged().collect { playing ->
                cleared?.cancel()
                if (playing) {
                    if (selectedSource.value == "KiwiSDR") cleared = launch {
                        delay(30_000)
                        if (state.value.playing) currentKiwiSite()?.let { markKiwi(it, false) }
                    }
                } else if (was && !userStopped) {
                    val why = Engine.sourceError()
                    _error.value = if (why.isBlank()) "Réception interrompue" else why
                    if (selectedSource.value == "KiwiSDR" && why.startsWith("Pas de place pour les applications")) {
                        currentKiwiSite()?.let { markKiwi(it, true) }
                    }
                }
                userStopped = false
                was = playing
            }
        }
    }

    /** Only the latest pick counts: an earlier, slower one is cancelled before it reaches the engine. */
    fun setKiwiSite(hostPort: String, name: String) {
        kiwiJob?.cancel()
        kiwiJob = viewModelScope.launch {
            val resolved = KiwiDirectory.resolve(hostPort.trim()) // cancelled here if a newer pick came
            if (resolved == null) {
                _error.value = "« $name » ne répond pas (récepteur éteint ou proxy kiwisdr.com indisponible)"
                return@launch
            }
            Engine.kiwiSetSite(resolved, name)
            _sourceMenu.value = Engine.sourceMenu()
        }
    }

    /** Refresh the settings menu while the sheet is open (status texts, device lists). */
    fun watchSourceMenu(open: Boolean) {
        menuPoller?.cancel()
        if (!open) return
        menuPoller = viewModelScope.launch {
            while (isActive) {
                if (Engine.ready.value) _sourceMenu.value = Engine.sourceMenu()
                delay(1000)
            }
        }
    }

    // ------------------------------------------------------------------ memories
    fun saveMemory(name: String) {
        val s = state.value
        viewModelScope.launch {
            store.addMemory(
                Memory(
                    name = name.ifBlank { formatFrequency(s.vfoFrequency) },
                    frequency = s.vfoFrequency,
                    mode = s.mode?.ordinal ?: Mode.NFM.ordinal,
                    bandwidth = s.vfoBandwidth.toFloat(),
                )
            )
        }
    }

    /** Band preset: mode, then bandwidth and step for that mode, then the frequency. */
    fun applyPreset(e: PresetEntry) {
        Engine.setMode(e.mode)
        Engine.setBandwidth(e.bandwidth)
        setStep(e.mode, e.step)
        tune(e.frequency)
    }

    fun recall(m: Memory) {
        Mode.of(m.mode)?.let { Engine.setMode(it) }
        if (m.bandwidth > 0) Engine.setBandwidth(m.bandwidth)
        tune(m.frequency)
    }

    fun renameMemory(m: Memory, name: String) = viewModelScope.launch { store.updateMemory(m.copy(name = name)) }
    fun deleteMemory(m: Memory) = viewModelScope.launch { store.deleteMemory(m.id) }
    fun restoreMemory(m: Memory) = viewModelScope.launch { store.restoreMemory(m) }
}

/** The FM broadcast band (Hz) */
val FM_BAND = 87.5e6..108.0e6
