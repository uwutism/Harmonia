package dev.harmonia.android

import android.content.Context
import android.content.Intent
import android.net.Uri
import androidx.core.content.ContextCompat
import java.io.File
import java.io.FileOutputStream
import java.io.InputStream
import java.lang.ref.WeakReference

sealed class ImageCopyOutcome {
    data class Success(val file: File, val bytesWritten: Long) : ImageCopyOutcome()
    data class TooLarge(val maxBytes: Long) : ImageCopyOutcome()
    object Empty : ImageCopyOutcome()
    data class Failed(val message: String) : ImageCopyOutcome()
}

/**
 * JNI bridge entrypoints called by `harmonia_android` Rust core and native callbacks
 * delivered back to Rust from Kotlin platform components.
 */
object HarmoniaBridge {
    const val MAX_PLAYLIST_IMAGE_BYTES: Long = 10L * 1024L * 1024L

    @Volatile
    private var libLoaded = false
    @Volatile
    private var appContext: Context? = null
    @Volatile
    private var activeActivity: WeakReference<HarmoniaActivity>? = null
    @Volatile
    private var lastSystemBarLight: Boolean? = null

    fun ensureLoaded() {
        if (!libLoaded) {
            synchronized(this) {
                if (!libLoaded) {
                    try {
                        System.loadLibrary("harmonia_android")
                        libLoaded = true
                    } catch (_: UnsatisfiedLinkError) {
                    }
                }
            }
        }
    }

    @JvmStatic
    fun initAppContext(context: Context) {
        ensureLoaded()
        val app = context.applicationContext ?: context
        appContext = app
        if (libLoaded) {
            try {
                nativeInitAppContext(app)
            } catch (_: UnsatisfiedLinkError) {
            }
        }
    }

    @JvmStatic
    fun registerActivity(activity: HarmoniaActivity?) {
        activeActivity = activity?.let { WeakReference(it) }
        val isLight = lastSystemBarLight
        if (activity != null && isLight != null) {
            activity.setSystemBarAppearance(isLight)
        }
    }

    @JvmStatic
    fun setSystemBarAppearance(isLight: Boolean) {
        lastSystemBarLight = isLight
        val act = activeActivity?.get()
        if (act != null && !act.isFinishing && !act.isDestroyed) {
            act.setSystemBarAppearance(isLight)
        }
    }

    @JvmStatic
    fun clearActivity(activity: HarmoniaActivity?) {
        if (activeActivity?.get() === activity) {
            activeActivity = null
        }
    }

    private fun resolveContext(context: Context?): Context? {
        return context?.applicationContext ?: context ?: appContext
    }

    @JvmStatic
    fun launchQrScanner(context: Context) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, QrScannerActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        ctx.startActivity(intent)
    }

    @JvmStatic
    fun isLiteBuild(): Boolean = BuildConfig.IS_LITE

    @JvmStatic
    fun getTailscaleStatusJson(context: Context): String {
        val ctx = resolveContext(context) ?: context
        return TailscaleHelper.getStatusJson(ctx)
    }

    @JvmStatic
    fun openOrConnectTailscale(context: Context): Boolean {
        val ctx = resolveContext(context) ?: context
        return TailscaleHelper.openOrConnectTailscale(ctx)
    }

    fun notifyTailscaleStatusChanged(context: Context) {
        if (isLiteBuild()) return
        ensureLoaded()
        if (libLoaded) {
            try {
                nativeOnTailscaleStatusChanged(getTailscaleStatusJson(context))
            } catch (_: UnsatisfiedLinkError) {
            }
        }
    }

    @JvmStatic
    fun launchSafFolderPicker(context: Context) {
        val act = activeActivity?.get()
        if (act == null || act.isFinishing || act.isDestroyed) {
            if (libLoaded) {
                try {
                    nativeOnSafScanError("Activity is unavailable")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
            return
        }
        act.launchSafFolderPicker()
    }

    @JvmStatic
    fun rescanSafFolder(context: Context) {
        val ctx = resolveContext(context) ?: return
        val prefs = ctx.getSharedPreferences(SafMusicScanner.PREFS_NAME, Context.MODE_PRIVATE)
        val uriStr = prefs.getString(SafMusicScanner.KEY_TREE_URI, null)
        if (uriStr.isNullOrBlank()) {
            if (libLoaded) {
                try {
                    nativeOnSafScanError("No music folder selected")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
            return
        }
        val folderName = prefs.getString(SafMusicScanner.KEY_FOLDER_NAME, null)
        val treeUri = Uri.parse(uriStr)
        val hasPersistedGrant = ctx.contentResolver.persistedUriPermissions.any {
            it.uri == treeUri && it.isReadPermission
        }
        if (!hasPersistedGrant) {
            if (libLoaded) {
                try {
                    nativeOnSafScanError("Folder permission was revoked; please re-select your music folder")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
            return
        }
        SafMusicScanner.scanAsync(ctx, treeUri, folderName)
    }

    @JvmStatic
    fun restoreSafFolder(context: Context) {
        val ctx = resolveContext(context) ?: return
        val prefs = ctx.getSharedPreferences(SafMusicScanner.PREFS_NAME, Context.MODE_PRIVATE)
        val uriStr = prefs.getString(SafMusicScanner.KEY_TREE_URI, null)
        if (uriStr.isNullOrBlank()) {
            return
        }
        val folderName = prefs.getString(SafMusicScanner.KEY_FOLDER_NAME, null)
        val treeUri = Uri.parse(uriStr)
        val hasPersistedGrant = ctx.contentResolver.persistedUriPermissions.any {
            it.uri == treeUri && it.isReadPermission
        }
        if (!hasPersistedGrant) {
            if (libLoaded) {
                try {
                    nativeOnSafScanError("Folder permission was revoked; please re-select your music folder")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
            return
        }
        SafMusicScanner.scanAsync(ctx, treeUri, folderName)
    }

    @JvmStatic
    fun launchImagePicker(context: Context) {
        val act = activeActivity?.get()
        if (act == null || act.isFinishing || act.isDestroyed) {
            if (libLoaded) {
                try {
                    nativeOnImagePickError("Activity is unavailable")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
            return
        }
        act.launchPlaylistImagePicker()
    }

    internal fun copyImageStreamWithLimit(
        input: InputStream,
        destFile: File,
        maxBytes: Long = MAX_PLAYLIST_IMAGE_BYTES
    ): ImageCopyOutcome {
        val parent = destFile.parentFile
        if (parent != null && !parent.exists()) {
            parent.mkdirs()
        }
        val tmp = File(destFile.parentFile ?: File("."), "${destFile.name}.tmp")
        val buf = ByteArray(16 * 1024)
        var total = 0L
        try {
            FileOutputStream(tmp).use { out ->
                while (true) {
                    val n = input.read(buf)
                    if (n <= 0) break
                    total += n.toLong()
                    if (total > maxBytes) {
                        tmp.delete()
                        return ImageCopyOutcome.TooLarge(maxBytes)
                    }
                    out.write(buf, 0, n)
                }
                out.fd.sync()
            }
            if (total == 0L) {
                tmp.delete()
                return ImageCopyOutcome.Empty
            }
            if (destFile.exists()) {
                destFile.delete()
            }
            if (!tmp.renameTo(destFile)) {
                tmp.copyTo(destFile, overwrite = true)
                tmp.delete()
            }
            return ImageCopyOutcome.Success(destFile, total)
        } catch (t: Throwable) {
            tmp.delete()
            return ImageCopyOutcome.Failed(t.message ?: "Failed to read image")
        }
    }

    @JvmStatic
    fun playStream(
        context: Context,
        streamUrl: String,
        token: String,
        trackId: String,
        title: String,
        artist: String,
        album: String,
        artworkUrl: String,
        durationMs: Long,
        volume: Float
    ) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_PLAY
            putExtra(HarmoniaAudioService.EXTRA_STREAM_URL, streamUrl)
            putExtra(HarmoniaAudioService.EXTRA_TOKEN, token)
            putExtra(HarmoniaAudioService.EXTRA_TRACK_ID, trackId)
            putExtra(HarmoniaAudioService.EXTRA_TITLE, title)
            putExtra(HarmoniaAudioService.EXTRA_ARTIST, artist)
            putExtra(HarmoniaAudioService.EXTRA_ALBUM, album)
            putExtra(HarmoniaAudioService.EXTRA_ARTWORK_URL, artworkUrl)
            putExtra(HarmoniaAudioService.EXTRA_DURATION_MS, durationMs)
            putExtra(HarmoniaAudioService.EXTRA_VOLUME, volume)
        }
        ContextCompat.startForegroundService(ctx, intent)
    }

    @JvmStatic
    fun pause(context: Context) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_PAUSE
        }
        ctx.startService(intent)
    }

    @JvmStatic
    fun resume(context: Context) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_RESUME
        }
        ctx.startService(intent)
    }

    @JvmStatic
    fun stop(context: Context) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_STOP
        }
        ctx.startService(intent)
    }

    @JvmStatic
    fun seekTo(context: Context, positionMs: Long) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_SEEK
            putExtra(HarmoniaAudioService.EXTRA_POSITION_MS, positionMs)
        }
        ctx.startService(intent)
    }

    @JvmStatic
    fun setVolume(context: Context, volume: Float) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_VOLUME
            putExtra(HarmoniaAudioService.EXTRA_VOLUME, volume)
        }
        ctx.startService(intent)
    }

    @JvmStatic
    fun switchStreamQuality(
        context: Context,
        streamUrl: String,
        authToken: String,
        trackId: String,
        positionMs: Long,
    ) {
        val ctx = resolveContext(context) ?: return
        val intent = Intent(ctx, HarmoniaAudioService::class.java).apply {
            action = HarmoniaAudioService.ACTION_SWITCH_QUALITY
            putExtra(HarmoniaAudioService.EXTRA_STREAM_URL, streamUrl)
            putExtra(HarmoniaAudioService.EXTRA_TOKEN, authToken)
            putExtra(HarmoniaAudioService.EXTRA_TRACK_ID, trackId)
            putExtra(HarmoniaAudioService.EXTRA_POSITION_MS, positionMs)
        }
        ctx.startService(intent)
    }

    fun dispatchPairingDeepLink(uri: Uri): Boolean {
        if (uri.scheme != "harmonia" || uri.host != "pair") {
            return false
        }
        ensureLoaded()
        nativeOnDeepLink(uri.toString())
        return true
    }

    @JvmStatic
    external fun nativeInitAppContext(appContext: Context)

    @JvmStatic
    external fun nativeOnForegroundChanged(foreground: Boolean)

    @JvmStatic
    external fun nativeOnSafeInsets(top: Float, bottom: Float, left: Float, right: Float)

    @JvmStatic
    external fun nativeOnSystemInsets(
        top: Float,
        bottom: Float,
        left: Float,
        right: Float,
        imeBottom: Float
    )

    @JvmStatic
    external fun nativeOnFontScale(fontScale: Float)

    @JvmStatic
    external fun nativeOnSystemAppearance(isDark: Boolean, reducedMotion: Boolean)

    @JvmStatic
    external fun nativeOnQrScanned(payload: String)

    @JvmStatic
    external fun nativeOnDeepLink(uri: String)

    @JvmStatic
    external fun nativeOnQrScanCancelled()

    @JvmStatic
    external fun nativeOnQrScanError(message: String)

    @JvmStatic
    external fun nativeOnImagePicked(path: String)

    @JvmStatic
    external fun nativeOnImagePickCancelled()

    @JvmStatic
    external fun nativeOnImagePickError(message: String)

    @JvmStatic
    external fun nativeOnPlaybackEvent(event: String, positionMs: Long)

    @JvmStatic
    external fun nativeOnSafScanComplete(treeUri: String, folderName: String, tracksJson: String)

    @JvmStatic
    external fun nativeOnSafScanError(message: String)

    @JvmStatic
    external fun nativeOnSafFolderCancelled()

    @JvmStatic
    external fun nativeStreamOpen(trackId: String, url: String, token: String, gen: Long): Long

    @JvmStatic
    external fun nativeStreamOpenCancellable(
        trackId: String,
        url: String,
        token: String,
        gen: Long,
        openToken: Long,
    ): Long

    @JvmStatic
    external fun nativeStreamCancelOpen(openToken: Long)

    @JvmStatic
    external fun nativeStreamLastError(): String

    @JvmStatic
    external fun nativeStreamInfo(sessionId: Long): String

    @JvmStatic
    external fun nativeStreamSize(sessionId: Long): Long

    @JvmStatic
    external fun nativeStreamReadAt(
        sessionId: Long,
        gen: Long,
        position: Long,
        buffer: ByteArray,
        offset: Int,
        size: Int
    ): Int

    @JvmStatic
    external fun nativeStreamClose(sessionId: Long)

    @JvmStatic
    external fun nativeOnNetworkChanged(kind: String)

    @JvmStatic
    external fun nativeOnTailscaleStatusChanged(statusJson: String)

    @JvmStatic
    external fun nativeOnStreamInfo(trackId: String, quality: String, format: String)
}
