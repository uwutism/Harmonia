# Harmonia Android R8 / ProGuard rules
# Preserve all JNI entry points and classes invoked from Rust via JNI reflection.

-keepclasseswithmembernames,includedescriptorclasses class * {
    native <methods>;
}

-keep class dev.harmonia.android.HarmoniaBridge { *; }
-keepclassmembers class dev.harmonia.android.HarmoniaBridge {
    public static void setSystemBarAppearance(boolean);
    public static native void nativeOnSystemAppearance(boolean, boolean);
}
-keep class dev.harmonia.android.HarmoniaBridge$* { *; }
-keep class dev.harmonia.android.HarmoniaActivity { *; }
-keepclassmembers class dev.harmonia.android.HarmoniaActivity {
    public void setSystemBarAppearance(boolean);
}
-keep class dev.harmonia.android.HarmoniaActivity$* { *; }
-keep class dev.harmonia.android.HarmoniaAudioService { *; }
-keep class dev.harmonia.android.HarmoniaAudioService$* { *; }
-keep class dev.harmonia.android.HarmoniaMediaDataSource { *; }
-keep class dev.harmonia.android.HarmoniaNetworkMonitor { *; }
-keep class dev.harmonia.android.HarmoniaNetworkMonitor$* { *; }
-keep class dev.harmonia.android.KeystoreSecureStorage { *; }
-keep class dev.harmonia.android.SafMusicScanner { *; }
-keep class dev.harmonia.android.SafMusicScanner$* { *; }
-keep class dev.harmonia.android.HarmoniaWindowInsetsHelper { *; }
-keep class dev.harmonia.android.HarmoniaPlaybackController { *; }
-keep class dev.harmonia.android.HarmoniaPlaybackController$* { *; }
-keep class dev.harmonia.android.QrScannerActivity { *; }
-keep class dev.harmonia.android.PortraitCaptureActivity { *; }

# Keep Android NativeActivity & Slint JNI classes if present
-keep class android.app.NativeActivity { *; }
-keep class com.slint.** { *; }
-keep class rs.slint.** { *; }

# Keep ZXing barcode scanner classes used in Full edition (unused classes remain shrinkable in Lite)
-keep class com.journeyapps.barcodescanner.CaptureActivity { *; }
-keep class com.journeyapps.barcodescanner.DecoratedBarcodeView { *; }
-keep class com.journeyapps.barcodescanner.BarcodeView { *; }
-keep class com.journeyapps.barcodescanner.CameraPreview { *; }
-keep class com.journeyapps.barcodescanner.ViewfinderView { *; }
-keep class com.google.zxing.client.android.** { *; }
