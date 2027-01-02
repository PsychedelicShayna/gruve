plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.android")
}

android {
    namespace = "dev.shayna.voiceportal"
    compileSdk = 34

    defaultConfig {
        applicationId = "dev.shayna.voiceportal.gruve"
        minSdk = 26
        targetSdk = 34
        versionCode = 14
        versionName = "1.0.0"
        testInstrumentationRunner = "android.test.InstrumentationTestRunner"
    }

    buildTypes {
        release {
            isMinifyEnabled = false
        }
    }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    kotlinOptions {
        jvmTarget = "17"
    }
}

// Tests use the SDK's optional legacy test APIs, not a downloaded test framework.
dependencies {
    implementation("com.google.zxing:core:3.5.4")
    val platformTests = android.sdkDirectory.resolve("platforms/android-${android.compileSdk}/optional")
    androidTestCompileOnly(files(platformTests.resolve("android.test.base.jar"),
        platformTests.resolve("android.test.runner.jar")))
}
