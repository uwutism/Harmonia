package dev.harmonia.android

import android.os.Bundle
import com.journeyapps.barcodescanner.CaptureActivity
import com.journeyapps.barcodescanner.DecoratedBarcodeView
import com.journeyapps.barcodescanner.camera.CameraSettings
import com.journeyapps.barcodescanner.camera.FitCenterStrategy

/**
 * Portrait-locked ZXing Embedded capture activity used by [QrScannerActivity] so QR framing
 * remains fixed in portrait orientation on Android phones, configured for continuous autofocus
 * (with safe auto fallback) and full-width preview capture for dense pairing QR codes.
 */
class PortraitCaptureActivity : CaptureActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val scannerView =
            findViewById<DecoratedBarcodeView>(com.google.zxing.client.android.R.id.zxing_barcode_scanner)
                ?: return
        scannerView.cameraSettings = scannerView.cameraSettings.apply {
            // Request continuous autofocus where supported; ZXing's CameraConfigurationUtils.setFocus
            // safely falls back to continuous-video, auto (driven by AutoFocusManager), macro, or edof.
            isContinuousFocusEnabled = true
            isAutoFocusEnabled = true
            focusMode = CameraSettings.FocusMode.CONTINUOUS
        }
        scannerView.barcodeView.apply {
            // Avoid CenterCropStrategy cropping horizontal sensor resolution on tall portrait displays.
            previewScalingStrategy = FitCenterStrategy()
            marginFraction = 0.05
        }
    }
}
