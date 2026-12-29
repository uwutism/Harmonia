package dev.harmonia.android

import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.Uri
import android.os.Build
import org.json.JSONObject
import java.net.Inet4Address
import java.net.NetworkInterface

/**
 * Helper for detecting Tailscale installation/VPN status and launching or connecting
 * the official Tailscale Android app (`com.tailscale.ipn`).
 */
object TailscaleHelper {
    const val TAILSCALE_PACKAGE = "com.tailscale.ipn"
    private const val CONNECT_ACTION = "com.tailscale.ipn.CONNECT_VPN"
    private const val IPN_RECEIVER_CLASS = "com.tailscale.ipn.IPNReceiver"
    private const val MARKET_URI = "market://details?id=$TAILSCALE_PACKAGE"
    private const val PLAY_STORE_URL = "https://play.google.com/store/apps/details?id=$TAILSCALE_PACKAGE"

    fun isTailscaleInstalled(context: Context): Boolean {
        val pm = context.packageManager
        return try {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
                pm.getPackageInfo(TAILSCALE_PACKAGE, PackageManager.PackageInfoFlags.of(0L))
            } else {
                @Suppress("DEPRECATION")
                pm.getPackageInfo(TAILSCALE_PACKAGE, 0)
            }
            true
        } catch (_: PackageManager.NameNotFoundException) {
            false
        } catch (_: Throwable) {
            false
        }
    }

    private fun isCarrierGradeNatIpv4(addr: Inet4Address): Boolean {
        val bytes = addr.address
        if (bytes.size != 4) return false
        val first = bytes[0].toInt() and 0xFF
        val second = bytes[1].toInt() and 0xFF
        // 100.64.0.0/10 -> first octet 100, second octet 64..127
        return first == 100 && second in 64..127
    }

    private fun findTailscaleIpv4(): String? {
        return try {
            val interfaces = NetworkInterface.getNetworkInterfaces() ?: return null
            while (interfaces.hasMoreElements()) {
                val iface = interfaces.nextElement()
                if (!iface.isUp || iface.isLoopback) continue
                val addrs = iface.inetAddresses
                while (addrs.hasMoreElements()) {
                    val addr = addrs.nextElement()
                    if (addr is Inet4Address && !addr.isLoopbackAddress && isCarrierGradeNatIpv4(addr)) {
                        return addr.hostAddress
                    }
                }
            }
            null
        } catch (_: Throwable) {
            null
        }
    }

    fun getStatusJson(context: Context): String {
        val installed = isTailscaleInstalled(context)
        val tailscaleIp = findTailscaleIpv4()

        var hasVpn = false
        var activeNetwork = "offline"

        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
        if (cm != null) {
            var hasWifi = false
            var hasEthernet = false
            var hasCellular = false

            @Suppress("DEPRECATION")
            val allNetworks = try {
                cm.allNetworks
            } catch (_: Throwable) {
                emptyArray()
            }
            for (net in allNetworks) {
                val caps = try {
                    cm.getNetworkCapabilities(net)
                } catch (_: Throwable) {
                    null
                } ?: continue
                if (caps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    hasVpn = true
                }
                if (caps.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)) {
                    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) hasWifi = true
                    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) hasEthernet = true
                    if (caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) hasCellular = true
                }
            }

            val activeCaps = try {
                cm.activeNetwork?.let { cm.getNetworkCapabilities(it) }
            } catch (_: Throwable) {
                null
            }
            if (activeCaps != null) {
                if (activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    hasVpn = true
                }
                activeNetwork = when {
                    activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
                    activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
                    activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "cellular"
                    activeCaps.hasTransport(NetworkCapabilities.TRANSPORT_VPN) -> when {
                        hasWifi -> "wifi"
                        hasEthernet -> "ethernet"
                        hasCellular -> "cellular"
                        else -> "vpn"
                    }
                    else -> "offline"
                }
            } else {
                activeNetwork = when {
                    hasWifi -> "wifi"
                    hasEthernet -> "ethernet"
                    hasCellular -> "cellular"
                    hasVpn -> "vpn"
                    else -> "offline"
                }
            }
        }

        val vpnActive = hasVpn || tailscaleIp != null
        return JSONObject()
            .put("installed", installed)
            .put("vpn_active", vpnActive)
            .put("tailscale_ip", if (tailscaleIp != null) tailscaleIp else JSONObject.NULL)
            .put("active_network", activeNetwork)
            .toString()
    }

    fun openOrConnectTailscale(context: Context): Boolean {
        val ctx = context.applicationContext ?: context
        if (isTailscaleInstalled(ctx)) {
            runCatching {
                val connectIntent = Intent(CONNECT_ACTION).apply {
                    setClassName(TAILSCALE_PACKAGE, IPN_RECEIVER_CLASS)
                }
                ctx.sendBroadcast(connectIntent)
            }
            val launchIntent = runCatching {
                ctx.packageManager.getLaunchIntentForPackage(TAILSCALE_PACKAGE)
            }.getOrNull()
            return if (launchIntent != null) {
                launchIntent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                runCatching {
                    ctx.startActivity(launchIntent)
                    true
                }.getOrDefault(false)
            } else {
                false
            }
        }

        val marketIntent = Intent(Intent.ACTION_VIEW, Uri.parse(MARKET_URI)).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        val openedMarket = runCatching {
            ctx.startActivity(marketIntent)
            true
        }.getOrDefault(false)
        if (openedMarket) {
            return true
        }

        val webIntent = Intent(Intent.ACTION_VIEW, Uri.parse(PLAY_STORE_URL)).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        return runCatching {
            ctx.startActivity(webIntent)
            true
        }.getOrDefault(false)
    }
}
