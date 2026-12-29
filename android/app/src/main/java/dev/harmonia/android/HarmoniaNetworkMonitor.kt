package dev.harmonia.android

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Handler
import android.os.Looper
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

internal data class NetworkSnapshot(
    val kind: String,
    val networkHandle: Long,
    val hasVpn: Boolean,
)

internal object HarmoniaNetworkClassifier {
    fun classify(
        hasInternet: Boolean,
        hasWifi: Boolean,
        hasCellular: Boolean,
        hasEthernet: Boolean,
        hasVpn: Boolean,
        underlyingTransports: List<String> = emptyList(),
        isMetered: Boolean? = null,
    ): String {
        if (!hasInternet) return "offline"
        if (hasWifi && hasCellular && hasVpn && isMetered == true) return "cellular"
        if (hasWifi) return "wifi"
        if (hasEthernet) return "ethernet"
        if (hasCellular) return "cellular"
        if (hasVpn) {
            if (isMetered == true && underlyingTransports.contains("cellular")) {
                return "cellular"
            }
            if (underlyingTransports.contains("wifi")) return "wifi"
            if (underlyingTransports.contains("ethernet")) return "ethernet"
            if (underlyingTransports.contains("cellular")) return "cellular"
            if (isMetered == true) return "cellular"
        }
        return "other"
    }

    fun classifyFromManager(cm: ConnectivityManager): String = snapshotFromManager(cm).kind

    fun snapshotFromManager(cm: ConnectivityManager): NetworkSnapshot {
        val active = cm.activeNetwork ?: return NetworkSnapshot("offline", 0L, false)
        val caps = cm.getNetworkCapabilities(active) ?: return NetworkSnapshot("offline", 0L, false)
        val hasInternet = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
        val hasWifi = caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)
        val hasCellular = caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)
        val hasEthernet = caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)
        val hasVpn = caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
        val notMeteredCap = caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_METERED)
        val isMetered = !notMeteredCap || cm.isActiveNetworkMetered

        val underlying = if (hasVpn && !hasWifi && !hasCellular && !hasEthernet) {
            resolveUnderlyingTransports(cm)
        } else {
            emptyList()
        }

        val kind = classify(
            hasInternet = hasInternet,
            hasWifi = hasWifi,
            hasCellular = hasCellular,
            hasEthernet = hasEthernet,
            hasVpn = hasVpn,
            underlyingTransports = underlying,
            isMetered = isMetered,
        )
        return NetworkSnapshot(
            kind = kind,
            networkHandle = active.networkHandle,
            hasVpn = hasVpn,
        )
    }

    private fun resolveUnderlyingTransports(cm: ConnectivityManager): List<String> {
        @Suppress("DEPRECATION")
        val networks = cm.allNetworks
        val validated = ArrayList<String>(networks.size)
        val unvalidatedFallback = ArrayList<String>(networks.size)

        for (net in networks) {
            val c = cm.getNetworkCapabilities(net) ?: continue
            if (!c.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) ||
                c.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
            ) {
                continue
            }
            val notSuspended = Build.VERSION.SDK_INT < Build.VERSION_CODES.P ||
                c.hasCapability(NetworkCapabilities.NET_CAPABILITY_NOT_SUSPENDED)
            if (!notSuspended) {
                continue
            }
            val transport = when {
                c.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
                c.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
                c.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
                else -> null
            } ?: continue

            if (c.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)) {
                validated.add(transport)
            } else {
                unvalidatedFallback.add(transport)
            }
        }
        return if (validated.isNotEmpty()) validated else unvalidatedFallback
    }
}

internal interface DebounceScheduler {
    fun schedule(delayMs: Long, action: () -> Unit): () -> Unit
}

/**
 * Pure state tracker that:
 * 1. Emits immediately on any non-offline snapshot change (including same-kind route/VPN epoch
 *    changes such as Tailscale toggling on/off over cellular or Wi-Fi SSID handover).
 * 2. Debounces transient `"offline"` drops (default 400ms) so Wi-Fi <-> cellular handovers do
 *    not emit spurious `wifi -> offline -> cellular` flaps.
 */
internal class NetworkTransitionTracker(
    private val offlineDebounceMs: Long = 400L,
    private val scheduler: DebounceScheduler,
    private val onEmit: (NetworkSnapshot, Long) -> Unit,
) {
    private val lock = Any()
    private var lastEmitted: NetworkSnapshot? = null
    private var pendingOfflineCancel: (() -> Unit)? = null
    private var pendingOfflineSnapshot: NetworkSnapshot? = null
    private var pendingOfflineSeq: Long = 0L
    private val epoch = AtomicLong(0L)

    fun currentEpoch(): Long = epoch.get()

    fun currentSnapshot(): NetworkSnapshot? = synchronized(lock) { lastEmitted }

    fun onInitial(snapshot: NetworkSnapshot) {
        val emittedEpoch: Long
        synchronized(lock) {
            pendingOfflineSeq += 1L
            pendingOfflineCancel?.invoke()
            pendingOfflineCancel = null
            pendingOfflineSnapshot = null
            if (lastEmitted == snapshot) return
            lastEmitted = snapshot
            emittedEpoch = epoch.incrementAndGet()
        }
        onEmit(snapshot, emittedEpoch)
    }

    fun onObserved(snapshot: NetworkSnapshot, recheck: () -> NetworkSnapshot = { snapshot }) {
        if (snapshot.kind != "offline") {
            val emittedEpoch: Long
            synchronized(lock) {
                pendingOfflineSeq += 1L
                pendingOfflineCancel?.invoke()
                pendingOfflineCancel = null
                pendingOfflineSnapshot = null
                if (lastEmitted == snapshot) return
                lastEmitted = snapshot
                emittedEpoch = epoch.incrementAndGet()
            }
            onEmit(snapshot, emittedEpoch)
            return
        }

        synchronized(lock) {
            if (lastEmitted?.kind == "offline" && lastEmitted == snapshot) {
                return
            }
            if (pendingOfflineCancel != null) {
                pendingOfflineSnapshot = snapshot
                return
            }
            val seq = pendingOfflineSeq + 1L
            pendingOfflineSeq = seq
            pendingOfflineSnapshot = snapshot
            pendingOfflineCancel = scheduler.schedule(offlineDebounceMs) {
                val confirmed = recheck()
                val shouldEmitEpoch: Long?
                synchronized(lock) {
                    if (pendingOfflineSeq != seq || pendingOfflineSnapshot == null) {
                        shouldEmitEpoch = null
                    } else {
                        pendingOfflineCancel = null
                        pendingOfflineSnapshot = null
                        if (lastEmitted == confirmed) {
                            shouldEmitEpoch = null
                        } else {
                            lastEmitted = confirmed
                            shouldEmitEpoch = epoch.incrementAndGet()
                        }
                    }
                }
                if (shouldEmitEpoch != null) {
                    onEmit(confirmed, shouldEmitEpoch)
                }
            }
        }
    }

    fun cancelPending() {
        synchronized(lock) {
            pendingOfflineSeq += 1L
            pendingOfflineCancel?.invoke()
            pendingOfflineCancel = null
            pendingOfflineSnapshot = null
        }
    }
}

internal object HarmoniaNetworkMonitor {
    private const val OFFLINE_DEBOUNCE_MS = 400L

    private val registered = AtomicBoolean(false)
    @Volatile
    private var lastKind: String = "other"
    @Volatile
    private var lastSnapshot: NetworkSnapshot = NetworkSnapshot("other", 0L, false)
    @Volatile
    private var callback: ConnectivityManager.NetworkCallback? = null
    @Volatile
    private var appCtx: Context? = null

    private val mainHandler by lazy { Handler(Looper.getMainLooper()) }

    private val tracker = NetworkTransitionTracker(
        offlineDebounceMs = OFFLINE_DEBOUNCE_MS,
        scheduler = object : DebounceScheduler {
            override fun schedule(delayMs: Long, action: () -> Unit): () -> Unit {
                val r = Runnable { action() }
                mainHandler.postDelayed(r, delayMs)
                return { mainHandler.removeCallbacks(r) }
            }
        },
        onEmit = { snap, _ ->
            lastKind = snap.kind
            lastSnapshot = snap
            HarmoniaBridge.nativeOnNetworkChanged(snap.kind)
            appCtx?.let { HarmoniaBridge.notifyTailscaleStatusChanged(it) }
        },
    )

    fun currentKind(): String = lastKind

    fun currentEpoch(): Long = tracker.currentEpoch()

    fun currentSnapshot(): NetworkSnapshot = lastSnapshot

    fun start(context: Context) {
        if (HarmoniaBridge.isLiteBuild()) return
        val ctx = context.applicationContext ?: context
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        appCtx = ctx

        val initial = HarmoniaNetworkClassifier.snapshotFromManager(cm)
        if (!registered.compareAndSet(false, true)) {
            tracker.onObserved(initial) { HarmoniaNetworkClassifier.snapshotFromManager(cm) }
            return
        }

        tracker.onInitial(initial)

        val cb = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                refresh(cm)
            }

            override fun onLost(network: Network) {
                refresh(cm)
            }

            override fun onCapabilitiesChanged(
                network: Network,
                networkCapabilities: NetworkCapabilities,
            ) {
                refresh(cm)
            }
        }
        callback = cb
        try {
            cm.registerDefaultNetworkCallback(cb)
        } catch (_: Exception) {
            registered.set(false)
            callback = null
        }
    }

    fun stop() {
        tracker.cancelPending()
        if (!registered.compareAndSet(true, false)) return
        val ctx = appCtx ?: return
        val cb = callback ?: return
        callback = null
        val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager ?: return
        try {
            cm.unregisterNetworkCallback(cb)
        } catch (_: Exception) {
        }
    }

    private fun refresh(cm: ConnectivityManager) {
        val snap = HarmoniaNetworkClassifier.snapshotFromManager(cm)
        tracker.onObserved(snap) { HarmoniaNetworkClassifier.snapshotFromManager(cm) }
    }
}
