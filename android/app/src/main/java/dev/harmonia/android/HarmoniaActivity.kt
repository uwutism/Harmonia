package dev.harmonia.android

import android.Manifest
import android.app.Activity
import android.app.NativeActivity
import android.content.Context
import android.content.Intent
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.provider.DocumentsContract
import android.provider.Settings
import android.view.View
import android.view.WindowManager
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsAnimationCompat
import androidx.core.view.WindowInsetsCompat
import java.io.File

/**
 * Main Slint NativeActivity host handling edge-to-edge WindowInsets forwarding (system bars,
 * display cutouts, and IME soft keyboard) into `HarmoniaBridge` without conflicting with Slint's
 * own decorView root listener, plus validated `harmonia://pair` deep-link dispatch.
 */
class HarmoniaActivity : NativeActivity() {
    companion object {
        private const val PAIRING_SCHEME = "harmonia"
        private const val PAIRING_HOST = "pair"
        private const val EXTRA_PAIRING_HANDLED = "dev.harmonia.android.EXTRA_PAIRING_HANDLED"
        private const val REQUEST_PICK_PLAYLIST_IMAGE = 1002
        private const val REQUEST_PICK_SAF_FOLDER = 1003
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.initAppContext(applicationContext)
        HarmoniaBridge.registerActivity(this)
        HarmoniaNetworkMonitor.start(applicationContext)
        handlePairingIntent(intent)
        WindowCompat.setDecorFitsSystemWindows(window, false)
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            window.attributes = window.attributes.apply {
                layoutInDisplayCutoutMode =
                    WindowManager.LayoutParams.LAYOUT_IN_DISPLAY_CUTOUT_MODE_SHORT_EDGES
            }
        }
        WindowCompat.getInsetsController(window, window.decorView)?.apply {
            isAppearanceLightStatusBars = false
            isAppearanceLightNavigationBars = false
        }

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS)
                != PackageManager.PERMISSION_GRANTED
            ) {
                ActivityCompat.requestPermissions(
                    this,
                    arrayOf(Manifest.permission.POST_NOTIFICATIONS),
                    1001
                )
            }
        }

        installInsetsObserver()
        HarmoniaBridge.nativeOnFontScale(resources.configuration.fontScale)
        dispatchSystemAppearance(resources.configuration)
    }

    private fun dispatchSystemAppearance(config: Configuration = resources.configuration) {
        val isDark = (config.uiMode and Configuration.UI_MODE_NIGHT_MASK) ==
            Configuration.UI_MODE_NIGHT_YES
        val reducedMotion = try {
            Settings.Global.getFloat(
                contentResolver,
                Settings.Global.ANIMATOR_DURATION_SCALE,
                1.0f
            ) == 0.0f
        } catch (_: Throwable) {
            false
        }
        try {
            HarmoniaBridge.nativeOnSystemAppearance(isDark, reducedMotion)
        } catch (_: UnsatisfiedLinkError) {
        }
    }

    fun setSystemBarAppearance(isLight: Boolean) {
        runOnUiThread {
            if (isFinishing || isDestroyed) return@runOnUiThread
            WindowCompat.getInsetsController(window, window.decorView)?.apply {
                isAppearanceLightStatusBars = isLight
                isAppearanceLightNavigationBars = isLight
            }
        }
    }

    private fun insetsTargetView(): View =
        findViewById<View>(android.R.id.content) ?: window.decorView

    private fun dispatchWindowInsets(insets: WindowInsetsCompat) {
        val density = resources.displayMetrics.density.coerceAtLeast(1.0f)
        val systemBars = insets.getInsets(WindowInsetsCompat.Type.systemBars())
        val cutout = insets.getInsets(WindowInsetsCompat.Type.displayCutout())
        val ime = insets.getInsets(WindowInsetsCompat.Type.ime())
        val logical = HarmoniaWindowInsetsHelper.computeLogicalInsets(
            systemTopPx = systemBars.top,
            systemBottomPx = systemBars.bottom,
            systemLeftPx = systemBars.left,
            systemRightPx = systemBars.right,
            cutoutTopPx = cutout.top,
            cutoutBottomPx = cutout.bottom,
            cutoutLeftPx = cutout.left,
            cutoutRightPx = cutout.right,
            imeBottomPx = ime.bottom,
            density = density
        )
        HarmoniaBridge.nativeOnSystemInsets(
            logical.topDp,
            logical.bottomDp,
            logical.leftDp,
            logical.rightDp,
            logical.imeBottomDp
        )
    }

    private fun installInsetsObserver() {
        // Attach on android.R.id.content rather than window.decorView because Slint's
        // SlintAndroidJavaHelper installs its own listener on decorView.getRootView().
        val target = insetsTargetView()
        ViewCompat.setOnApplyWindowInsetsListener(target) { _, insets ->
            dispatchWindowInsets(insets)
            insets
        }
        ViewCompat.setWindowInsetsAnimationCallback(
            target,
            object : WindowInsetsAnimationCompat.Callback(
                WindowInsetsAnimationCompat.Callback.DISPATCH_MODE_CONTINUE_ON_SUBTREE
            ) {
                override fun onProgress(
                    insets: WindowInsetsCompat,
                    runningAnimations: MutableList<WindowInsetsAnimationCompat>
                ): WindowInsetsCompat {
                    dispatchWindowInsets(insets)
                    return insets
                }
            }
        )
        ViewCompat.getRootWindowInsets(target)?.let(::dispatchWindowInsets)
        target.post { ViewCompat.requestApplyInsets(target) }
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        setIntent(intent)
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.initAppContext(applicationContext)
        handlePairingIntent(intent)
    }

    override fun onStart() {
        super.onStart()
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.initAppContext(applicationContext)
        HarmoniaBridge.registerActivity(this)
        HarmoniaNetworkMonitor.start(applicationContext)
        HarmoniaBridge.nativeOnForegroundChanged(true)
        ViewCompat.requestApplyInsets(insetsTargetView())
        HarmoniaBridge.nativeOnFontScale(resources.configuration.fontScale)
        dispatchSystemAppearance(resources.configuration)
    }

    private fun handlePairingIntent(incoming: Intent?) {
        if (incoming == null) return
        if ((incoming.flags and Intent.FLAG_ACTIVITY_LAUNCHED_FROM_HISTORY) != 0) return
        if (incoming.getBooleanExtra(EXTRA_PAIRING_HANDLED, false)) return
        if (incoming.action != Intent.ACTION_VIEW) return
        val data: Uri = incoming.data ?: return
        if (data.scheme != PAIRING_SCHEME || data.host != PAIRING_HOST) return

        incoming.putExtra(EXTRA_PAIRING_HANDLED, true)
        HarmoniaBridge.dispatchPairingDeepLink(data)
    }

    override fun onResume() {
        super.onResume()
        HarmoniaBridge.registerActivity(this)
        HarmoniaBridge.nativeOnForegroundChanged(true)
        ViewCompat.requestApplyInsets(insetsTargetView())
        HarmoniaBridge.nativeOnFontScale(resources.configuration.fontScale)
        dispatchSystemAppearance(resources.configuration)
        if (!HarmoniaBridge.isLiteBuild()) {
            HarmoniaBridge.notifyTailscaleStatusChanged(applicationContext)
        }
    }

    fun launchSafFolderPicker() {
        runOnUiThread {
            val intent = Intent(Intent.ACTION_OPEN_DOCUMENT_TREE).apply {
                addFlags(
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or
                        Intent.FLAG_GRANT_PERSISTABLE_URI_PERMISSION
                )
            }
            try {
                startActivityForResult(intent, REQUEST_PICK_SAF_FOLDER)
            } catch (t: Throwable) {
                try {
                    HarmoniaBridge.nativeOnSafScanError(t.message ?: "Unable to open folder picker")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
        }
    }

    fun launchPlaylistImagePicker() {
        runOnUiThread {
            val docIntent = Intent(Intent.ACTION_OPEN_DOCUMENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
                putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("image/png", "image/jpeg", "image/webp"))
                addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
            }
            val fallbackIntent = Intent(Intent.ACTION_GET_CONTENT).apply {
                addCategory(Intent.CATEGORY_OPENABLE)
                type = "image/*"
                putExtra(Intent.EXTRA_MIME_TYPES, arrayOf("image/png", "image/jpeg", "image/webp"))
            }
            val chosen = if (docIntent.resolveActivity(packageManager) != null) {
                docIntent
            } else {
                fallbackIntent
            }
            try {
                startActivityForResult(chosen, REQUEST_PICK_PLAYLIST_IMAGE)
            } catch (t: Throwable) {
                HarmoniaBridge.nativeOnImagePickError(t.message ?: "Unable to open image picker")
            }
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        if (requestCode == REQUEST_PICK_SAF_FOLDER) {
            if (resultCode != Activity.RESULT_OK) {
                try {
                    HarmoniaBridge.nativeOnSafFolderCancelled()
                } catch (_: UnsatisfiedLinkError) {
                }
                return
            }
            val treeUri = data?.data
            if (treeUri == null) {
                try {
                    HarmoniaBridge.nativeOnSafFolderCancelled()
                } catch (_: UnsatisfiedLinkError) {
                }
                return
            }
            try {
                val takeFlags = (data.flags and Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    .let { if (it != 0) it else Intent.FLAG_GRANT_READ_URI_PERMISSION }
                contentResolver.takePersistableUriPermission(treeUri, takeFlags)
                val rootDocId = DocumentsContract.getTreeDocumentId(treeUri)
                val folderName = SafMusicScanner.resolveFolderName(this, treeUri, rootDocId, null)
                getSharedPreferences(SafMusicScanner.PREFS_NAME, Context.MODE_PRIVATE)
                    .edit()
                    .putString(SafMusicScanner.KEY_TREE_URI, treeUri.toString())
                    .putString(SafMusicScanner.KEY_FOLDER_NAME, folderName)
                    .apply()
                SafMusicScanner.scanAsync(applicationContext, treeUri, folderName)
            } catch (t: Throwable) {
                try {
                    HarmoniaBridge.nativeOnSafScanError(t.message ?: "Unable to access selected folder")
                } catch (_: UnsatisfiedLinkError) {
                }
            }
            return
        }
        if (requestCode == REQUEST_PICK_PLAYLIST_IMAGE) {
            if (resultCode != Activity.RESULT_OK) {
                HarmoniaBridge.nativeOnImagePickCancelled()
                return
            }
            val uri = data?.data
            if (uri == null) {
                HarmoniaBridge.nativeOnImagePickCancelled()
                return
            }
            val resolver = contentResolver
            val destFile = File(cacheDir, "picked_playlist_cover.img")
            Thread {
                try {
                    val stream = resolver.openInputStream(uri)
                    if (stream == null) {
                        HarmoniaBridge.nativeOnImagePickError("Unable to read selected image")
                        return@Thread
                    }
                    stream.use { input ->
                        when (val outcome = HarmoniaBridge.copyImageStreamWithLimit(input, destFile)) {
                            is ImageCopyOutcome.Success ->
                                HarmoniaBridge.nativeOnImagePicked(outcome.file.absolutePath)
                            is ImageCopyOutcome.TooLarge ->
                                HarmoniaBridge.nativeOnImagePickError("FILE_TOO_LARGE:${outcome.maxBytes}")
                            ImageCopyOutcome.Empty ->
                                HarmoniaBridge.nativeOnImagePickError("EMPTY_IMAGE")
                            is ImageCopyOutcome.Failed ->
                                HarmoniaBridge.nativeOnImagePickError(outcome.message)
                        }
                    }
                } catch (t: Throwable) {
                    HarmoniaBridge.nativeOnImagePickError(t.message ?: "Unable to open image")
                }
            }.start()
            return
        }
        super.onActivityResult(requestCode, resultCode, data)
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        HarmoniaBridge.nativeOnFontScale(newConfig.fontScale)
        dispatchSystemAppearance(newConfig)
        ViewCompat.requestApplyInsets(insetsTargetView())
    }

    override fun onStop() {
        HarmoniaBridge.nativeOnForegroundChanged(false)
        super.onStop()
    }

    override fun onDestroy() {
        // Keep HarmoniaNetworkMonitor app-scoped so background playback in HarmoniaAudioService
        // continues receiving Wi-Fi <-> cellular and VPN/Tailscale transitions when the Activity
        // is destroyed while audio is playing.
        HarmoniaBridge.clearActivity(this)
        super.onDestroy()
    }
}
