package dev.harmonia.android

import android.Manifest
import android.content.pm.PackageManager
import android.os.Bundle
import androidx.activity.ComponentActivity
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import com.google.zxing.DecodeHintType
import com.journeyapps.barcodescanner.ScanContract
import com.journeyapps.barcodescanner.ScanOptions

/**
 * Dedicated portrait-locked camera QR-code capture activity launching ZXing Embedded and returning
 * the scanned payload (or explicit cancellation/error) back into Rust via [HarmoniaBridge].
 */
class QrScannerActivity : ComponentActivity() {
    private var outcomeDispatched = false

    private val scanLauncher = registerForActivityResult(ScanContract()) { result ->
        val contents = result.contents
        if (contents == null) {
            dispatchCancelled()
        } else if (contents.isBlank()) {
            dispatchError("Scanned QR code is empty")
        } else {
            dispatchScanned(contents)
        }
        finish()
    }

    private val permissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (granted) {
                launchBarcodeReader()
            } else {
                dispatchError("Camera permission denied")
                finish()
            }
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA)
            == PackageManager.PERMISSION_GRANTED
        ) {
            launchBarcodeReader()
        } else {
            permissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    override fun onDestroy() {
        if (isFinishing && !outcomeDispatched) {
            dispatchCancelled()
        }
        super.onDestroy()
    }

    private fun launchBarcodeReader() {
        val options = ScanOptions().apply {
            setCaptureActivity(PortraitCaptureActivity::class.java)
            setDesiredBarcodeFormats(ScanOptions.QR_CODE)
            setPrompt("Scan Harmonia Desktop pairing QR")
            setBeepEnabled(false)
            setOrientationLocked(true)
            // Enable denser row scanning in ZXing FinderPatternFinder for Version 13-14 QRs.
            addExtra(DecodeHintType.TRY_HARDER.name, true)
        }
        try {
            scanLauncher.launch(options)
        } catch (e: Exception) {
            dispatchError(e.message ?: "Unable to start QR scanner")
            finish()
        }
    }

    private fun dispatchScanned(payload: String) {
        if (outcomeDispatched) return
        outcomeDispatched = true
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.nativeOnQrScanned(payload)
    }

    private fun dispatchCancelled() {
        if (outcomeDispatched) return
        outcomeDispatched = true
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.nativeOnQrScanCancelled()
    }

    private fun dispatchError(message: String) {
        if (outcomeDispatched) return
        outcomeDispatched = true
        HarmoniaBridge.ensureLoaded()
        HarmoniaBridge.nativeOnQrScanError(message)
    }
}
