import java.io.File
import java.util.Properties

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

fun readLocalProperty(rootDir: File, key: String): String? {
    val file = File(rootDir, "local.properties")
    if (!file.isFile) return null
    val props = Properties()
    file.inputStream().use { props.load(it) }
    return props.getProperty(key)?.takeIf { it.isNotBlank() }
}

fun parseJavaMajor(home: File): Int? {
    val releaseFile = File(home, "release")
    if (releaseFile.isFile) {
        val text = releaseFile.readText()
        val match = Regex("""JAVA_VERSION="(\d+)""").find(text)
        val major = match?.groupValues?.getOrNull(1)?.toIntOrNull()
        if (major != null) return major
    }
    val nameMatch = Regex("""jdk-?(\d+)""").find(home.name)
    return nameMatch?.groupValues?.getOrNull(1)?.toIntOrNull()
}

fun isCompatibleJdk(dir: File): Boolean {
    val hasJavac = File(dir, "bin/javac").isFile || File(dir, "bin/javac.exe").isFile
    if (!hasJavac) return false
    val major = parseJavaMajor(dir) ?: return false
    return major in 17..20
}

fun discoverCompatibleJavaHome(): File? {
    System.getenv("JAVA_HOME")?.let(::File)?.takeIf(::isCompatibleJdk)?.let { return it }
    System.getProperty("java.home")?.let(::File)?.let { jh ->
        val candidate = if (jh.name == "jre" && jh.parentFile != null) jh.parentFile else jh
        if (isCompatibleJdk(candidate)) return candidate
    }
    val userHome = System.getProperty("user.home")?.let(::File)
    val roots = buildList {
        if (userHome != null) {
            add(File(userHome, "tools"))
            add(File(userHome, ".jdks"))
            add(File(userHome, "AppData/Local/Programs"))
        }
        add(File("C:/Program Files/Eclipse Adoptium"))
        add(File("C:/Program Files/Java"))
        add(File("C:/Program Files/Android/Android Studio/jbr"))
        add(File("/usr/lib/jvm"))
        add(File("/Library/Java/JavaVirtualMachines"))
    }
    for (root in roots) {
        if (!root.exists()) continue
        if (isCompatibleJdk(root)) return root
        val children = root.listFiles()?.sortedByDescending { it.name } ?: continue
        for (child in children) {
            val direct = if (isCompatibleJdk(child)) child else File(child, "Contents/Home")
            if (isCompatibleJdk(direct)) return direct
        }
    }
    return null
}

fun discoverAndroidJar(sdkDir: File, compileSdkVersion: Int): File? {
    System.getenv("ANDROID_JAR")?.let(::File)?.takeIf { it.isFile }?.let { return it }
    val preferred = File(sdkDir, "platforms/android-$compileSdkVersion/android.jar")
    if (preferred.isFile) return preferred
    val platforms = File(sdkDir, "platforms")
    return platforms.listFiles()
        ?.mapNotNull { dir -> File(dir, "android.jar").takeIf { it.isFile } }
        ?.sortedByDescending { it.parentFile.name }
        ?.firstOrNull()
}

android {
    namespace = "dev.harmonia.android"
    compileSdk = 34
    ndkVersion = "26.3.11579264"

    defaultConfig {
        applicationId = "dev.harmonia.android"
        minSdk = 26
        targetSdk = 34
        versionCode = 1
        versionName = "0.1.0"

        val configuredAbis = providers.gradleProperty("harmonia.abis")
            .orElse("arm64-v8a,x86_64")
            .get()
            .split(",")
            .map { it.trim() }
            .filter { it.isNotEmpty() }

        ndk {
            abiFilters += configuredAbis
        }
    }

    buildFeatures {
        buildConfig = true
    }

    flavorDimensions += "edition"
    productFlavors {
        create("full") {
            dimension = "edition"
            applicationId = "dev.harmonia.android"
            buildConfigField("boolean", "IS_LITE", "false")
        }
        create("lite") {
            dimension = "edition"
            applicationId = "dev.harmonia.android.lite"
            resValue("string", "app_name", "Harmonia Lite")
            buildConfigField("boolean", "IS_LITE", "true")
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            signingConfig = signingConfigs.getByName("debug")
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    packaging {
        jniLibs {
            useLegacyPackaging = true
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    kotlinOptions {
        jvmTarget = "17"
    }

    sourceSets {
        getByName("main") {
            jniLibs.setSrcDirs(emptyList<String>())
        }
        getByName("full") {
            // Native Rust shared libraries (`libharmonia_android.so`) built via cargo-ndk
            jniLibs.srcDirs("src/full/jniLibs")
        }
        getByName("lite") {
            // Native Rust shared libraries (`libharmonia_android.so`, lite feature) built via cargo-ndk
            jniLibs.srcDirs("src/lite/jniLibs")
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.13.1")
    implementation("androidx.activity:activity-ktx:1.9.2")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    implementation("com.google.zxing:core:3.4.1")

    val gradleLibDir = gradle.gradleHomeDir?.resolve("lib")
    val localJunit = gradleLibDir?.listFiles()
        ?.firstOrNull { it.name.startsWith("junit-4.") && it.extension == "jar" }
    val localHamcrest = gradleLibDir?.listFiles()
        ?.firstOrNull { it.name.startsWith("hamcrest-core-") && it.extension == "jar" }
    if (localJunit != null) {
        testImplementation(files(listOfNotNull(localJunit, localHamcrest)))
    } else {
        testImplementation("junit:junit:4.13.2")
    }
}

val skipCargoNdk = providers.gradleProperty("harmonia.skipCargoNdk")
    .map { it.equals("true", ignoreCase = true) }
    .orElse(false)

fun configureCargoNdkEnv(
    exec: Exec,
    releaseMode: Boolean,
    outputDir: String,
    features: String,
) {
    val sdkDir = android.sdkDirectory
    val ndkDir = runCatching { android.ndkDirectory }.getOrNull()
        ?: System.getenv("ANDROID_NDK_HOME")?.let(::File)
        ?: readLocalProperty(rootDir, "ndk.dir")?.let(::File)
        ?: File(sdkDir, "ndk/${android.ndkVersion}")
    val androidJar = discoverAndroidJar(sdkDir, android.compileSdk ?: 34)
    val javaHome = discoverCompatibleJavaHome()
    val abis = providers.gradleProperty("harmonia.abis")
        .orElse("arm64-v8a")
        .get()
        .split(",")
        .map { it.trim() }
        .filter { it.isNotEmpty() }

    exec.workingDir = rootProject.projectDir
    exec.environment("ANDROID_HOME", sdkDir.absolutePath)
    exec.environment("ANDROID_SDK_ROOT", sdkDir.absolutePath)
    if (ndkDir.exists()) {
        exec.environment("ANDROID_NDK_HOME", ndkDir.absolutePath)
    }
    if (androidJar != null) {
        exec.environment("ANDROID_JAR", androidJar.absolutePath)
    }
    if (javaHome != null) {
        exec.environment("JAVA_HOME", javaHome.absolutePath)
    }

    val args = mutableListOf("ndk")
    for (abi in abis) {
        args.add("-t")
        args.add(abi)
    }
    args.addAll(
        listOf(
            "-o",
            outputDir,
            "build",
            "--lib",
            "--features",
            features,
            "--offline",
            "--locked",
        )
    )
    if (releaseMode) {
        args.add("--release")
    }
    exec.commandLine(listOf("cargo") + args)
}

val cargoNdkFullDebug by tasks.registering(Exec::class) {
    group = "rust"
    description = "Compile libharmonia_android.so (full debug) via cargo-ndk."
    onlyIf { !skipCargoNdk.get() }
    doFirst {
        configureCargoNdkEnv(
            this as Exec,
            releaseMode = false,
            outputDir = "app/src/full/jniLibs",
            features = "android-app",
        )
    }
}

val cargoNdkFullRelease by tasks.registering(Exec::class) {
    group = "rust"
    description = "Compile libharmonia_android.so (full release) via cargo-ndk."
    onlyIf { !skipCargoNdk.get() }
    doFirst {
        configureCargoNdkEnv(
            this as Exec,
            releaseMode = true,
            outputDir = "app/src/full/jniLibs",
            features = "android-app",
        )
    }
}

val cargoNdkLiteDebug by tasks.registering(Exec::class) {
    group = "rust"
    description = "Compile libharmonia_android.so (lite debug) via cargo-ndk."
    onlyIf { !skipCargoNdk.get() }
    doFirst {
        configureCargoNdkEnv(
            this as Exec,
            releaseMode = false,
            outputDir = "app/src/lite/jniLibs",
            features = "android-app,lite",
        )
    }
}

val cargoNdkLiteRelease by tasks.registering(Exec::class) {
    group = "rust"
    description = "Compile libharmonia_android.so (lite release) via cargo-ndk."
    onlyIf { !skipCargoNdk.get() }
    doFirst {
        configureCargoNdkEnv(
            this as Exec,
            releaseMode = true,
            outputDir = "app/src/lite/jniLibs",
            features = "android-app,lite",
        )
    }
}

afterEvaluate {
    tasks.matching { it.name == "mergeFullDebugJniLibFolders" }.configureEach {
        dependsOn(cargoNdkFullDebug)
    }
    tasks.matching { it.name == "mergeFullReleaseJniLibFolders" }.configureEach {
        dependsOn(cargoNdkFullRelease)
    }
    tasks.matching { it.name == "mergeLiteDebugJniLibFolders" }.configureEach {
        dependsOn(cargoNdkLiteDebug)
    }
    tasks.matching { it.name == "mergeLiteReleaseJniLibFolders" }.configureEach {
        dependsOn(cargoNdkLiteRelease)
    }
}
