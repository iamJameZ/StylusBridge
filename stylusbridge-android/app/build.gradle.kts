import java.util.Properties
import java.io.File

plugins {
    alias(libs.plugins.androidApplication)
    alias(libs.plugins.kotlinAndroid)
    alias(libs.plugins.compose.compiler)
}

// Release builds are signed with the key described in keystore.properties, which
// is not in the repository. Without it, they are left unsigned.
val signing = Properties().apply {
    rootProject.file("keystore.properties").takeIf { it.exists() }?.inputStream()?.use { load(it) }
}

android {
    namespace = "com.stylusbridge"
    compileSdk = 34

    defaultConfig {
        applicationId = "com.stylusbridge"
        minSdk = 24
        targetSdk = 34
        versionCode = 3
        versionName = "1.1.1"

        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }

    signingConfigs {
        if (!signing.isEmpty) create("release") {
            storeFile = file(signing.getProperty("storeFile"))
            storePassword = signing.getProperty("storePassword")
            keyAlias = signing.getProperty("keyAlias")
            keyPassword = signing.getProperty("keyPassword")
        }
    }

    buildTypes {
        release {
            signingConfig = signingConfigs.findByName("release")
            isMinifyEnabled = false
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }

    testOptions {
        unitTests { isIncludeAndroidResources = true }
    }

    buildFeatures {
        compose = true
        buildConfig = true
    }

    compileOptions {
        // Bump to Java 11 for better Compose support
        sourceCompatibility = JavaVersion.VERSION_11
        targetCompatibility = JavaVersion.VERSION_11
    }

    kotlinOptions {
        jvmTarget = "11"
    }

    dependenciesInfo {
        includeInApk = false
        includeInBundle = false
    }
}

// Build libstylusbridge_core.so for the three supported ABIs when cargo-ndk is
// available. If it is not installed, prebuilt libraries in app/src/main/jniLibs
// are used instead (and unit tests fall back to the Kotlin PacketRingBuffer).
val buildRustCore by tasks.registering(Exec::class) {
    val cargoNdk = File(System.getProperty("user.home"), ".cargo/bin/cargo-ndk")
    onlyIf { cargoNdk.exists() }
    workingDir = rootProject.file("../stylusbridge-core")
    commandLine(
        cargoNdk.absolutePath,
        "-t", "arm64-v8a", "-t", "armeabi-v7a", "-t", "x86_64",
        "-o", project.file("src/main/jniLibs").absolutePath,
        "build", "--release",
    )
}

tasks.named("preBuild") {
    dependsOn(buildRustCore)
}

dependencies {
    // --- Existing Dependencies ---
    implementation(libs.appcompat)
    implementation(libs.material)
    implementation(libs.activity)
    implementation(libs.constraintlayout)
    testImplementation(libs.junit)
    testImplementation("org.robolectric:robolectric:4.14.1")
    androidTestImplementation(libs.ext.junit)
    androidTestImplementation(libs.espresso.core)
    implementation(libs.kotlinx.coroutines.android)
    implementation(libs.androidx.lifecycle.runtime.ktx)


    // --- JETPACK COMPOSE (PHASE 4) ---
    // The "Bill of Materials" (BOM) ensures all Compose libraries use compatible versions
    val composeBom = platform("androidx.compose:compose-bom:2024.02.00")
    implementation(composeBom)
    androidTestImplementation(composeBom)

    // Material Design 3 (The modern Android standard)
    implementation("androidx.compose.material3:material3")

    // Android Studio Preview Support
    implementation("androidx.compose.ui:ui-tooling-preview")
    debugImplementation("androidx.compose.ui:ui-tooling")

    // UI Tests
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    // Integration with Activities (Critical for setContent)
    implementation("androidx.activity:activity-compose:1.8.2")

    // Core Graphics & Icons
    implementation("androidx.compose.ui:ui")
    implementation("androidx.compose.ui:ui-graphics")
    implementation("androidx.compose.material:material-icons-extended") // Optional: Full icon set
}