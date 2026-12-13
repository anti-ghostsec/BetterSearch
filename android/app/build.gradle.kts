plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
    id("org.jetbrains.kotlin.plugin.serialization")
}

// One version for both apps: the desktop crate's. The code Android compares on an update
// is made from it (0.1.18 is 118), so a newer version always installs over an older one.
val appVersion: String = rootProject.file("../crates/app/Cargo.toml").readLines()
    .first { it.startsWith("version = ") }.substringAfter('"').substringBefore('"')
val appVersionCode: Int = appVersion.split('.').map { it.toInt() }.let { (major, minor, patch) -> major * 10000 + minor * 100 + patch }

android {
    namespace = "app.bettersearch"
    compileSdk = 37
    ndkVersion = "29.0.14206865"

    defaultConfig {
        applicationId = "app.bettersearch"
        minSdk = 29
        targetSdk = 36
        versionCode = appVersionCode
        versionName = appVersion
        // Phones, and x86_64 for emulators and PCs running Android.
        ndk { abiFilters += listOf("arm64-v8a", "x86_64") }
    }

    sourceSets.getByName("main").jniLibs.directories.add(layout.buildDirectory.dir("jniLibs").get().asFile.path)

    // Release signing comes from your user-level ~/.gradle/gradle.properties, never this repo:
    // BETTERSEARCH_STORE_FILE, BETTERSEARCH_STORE_PASSWORD, BETTERSEARCH_KEY_ALIAS, BETTERSEARCH_KEY_PASSWORD.
    val storeFile = providers.gradleProperty("BETTERSEARCH_STORE_FILE").orNull
    signingConfigs {
        if (storeFile != null) create("release") {
            this.storeFile = file(storeFile)
            storePassword = providers.gradleProperty("BETTERSEARCH_STORE_PASSWORD").get()
            keyAlias = providers.gradleProperty("BETTERSEARCH_KEY_ALIAS").get()
            keyPassword = providers.gradleProperty("BETTERSEARCH_KEY_PASSWORD").get()
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
            if (storeFile != null) signingConfig = signingConfigs.getByName("release")
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }
}

// The Java half of rustls-platform-verifier must be the version the Rust half was built
// with, so it's read from the bridge's Cargo.lock rather than written here.
val verifierVersion: String = rootProject.file("native/Cargo.lock").readLines().let { lines ->
    val at = lines.indexOfFirst { it.trim() == "name = \"rustls-platform-verifier-android\"" }
    require(at >= 0) { "rustls-platform-verifier-android is not in native/Cargo.lock" }
    Regex("\"([^\"]+)\"").find(lines[at + 1])!!.groupValues[1]
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.09.00"))
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.activity:activity-compose:1.13.0")
    implementation("androidx.core:core-ktx:1.19.1")
    implementation("androidx.lifecycle:lifecycle-process:2.11.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.0")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("org.jetbrains.kotlinx:kotlinx-serialization-json:1.12.0")
    implementation("org.rustls:rustls-platform-verifier:$verifierVersion")
}

// ---- Native code: bettersearch-core behind the JNI bridge, built with cargo ----------------

val nativeDir = rootProject.file("native")
val coreDir = rootProject.file("../crates/core")
val isWindows = System.getProperty("os.name").lowercase().contains("windows")
val ndkHost = when {
    isWindows -> "windows-x86_64"
    System.getProperty("os.name").lowercase().contains("mac") -> "darwin-x86_64"
    else -> "linux-x86_64"
}

// Each Android ABI the app ships for, with the Rust target that builds it.
val androidTargets = mapOf("arm64-v8a" to "aarch64-linux-android", "x86_64" to "x86_64-linux-android")

val cargoAndroid by tasks.registering(Exec::class) {
    description = "Builds the native library for Android (arm64 and x86_64)."
    workingDir = nativeDir
    inputs.dir(nativeDir.resolve("src"))
    inputs.dir(coreDir.resolve("src"))
    inputs.files(nativeDir.resolve("Cargo.toml"), nativeDir.resolve("Cargo.lock"), coreDir.resolve("Cargo.toml"))
    androidTargets.values.forEach { outputs.file(nativeDir.resolve("target/$it/release/libbettersearch_jni.so")) }
    commandLine(listOf("cargo", "build", "--release", "--locked") + androidTargets.values.flatMap { listOf("--target", it) })
    environment("CARGO_BUILD_JOBS", providers.gradleProperty("cargoJobs").getOrElse("4"))
    doFirst {
        val ndk = androidComponents.sdkComponents.sdkDirectory.get().asFile.resolve("ndk/${android.ndkVersion}")
        val bin = ndk.resolve("toolchains/llvm/prebuilt/$ndkHost/bin")
        androidTargets.values.forEach { target ->
            val clang = bin.resolve("${target}29-clang" + if (isWindows) ".cmd" else "")
            environment("CARGO_TARGET_" + target.uppercase().replace('-', '_') + "_LINKER", clang.path)
            // C parts (SQLite, the crypto) are built with the same compiler.
            environment("CC_" + target.replace('-', '_'), clang.path)
            environment("AR_" + target.replace('-', '_'), bin.resolve("llvm-ar").path)
        }
    }
}

val copyJniLibs by tasks.registering(Copy::class) {
    dependsOn(cargoAndroid)
    androidTargets.forEach { (abi, target) ->
        from(nativeDir.resolve("target/$target/release/libbettersearch_jni.so")) { into(abi) }
    }
    into(layout.buildDirectory.dir("jniLibs"))
}
tasks.named("preBuild") { dependsOn(copyJniLibs) }
