plugins {
    id("com.android.application")
}

android {
    // The id of the app on every phone: an APK with another one is another app, with its own
    // data. It must never change.
    namespace = "app.fourify.player"
    compileSdk = 36

    defaultConfig {
        applicationId = "app.fourify.player"
        // Android 10: Vulkan everywhere, for wgpu.
        minSdk = 29
        // 35 lets the app opt out of drawing under the system bars (res/values/themes.xml).
        targetSdk = 35
        // The workflow passes the version of the build; by hand it is 1 and 0.0.0.
        versionCode = (findProperty("fourifyVersionCode") as String?)?.toInt() ?: 1
        versionName = findProperty("fourifyVersionName") as String? ?: "0.0.0"
        ndk {
            abiFilters += "arm64-v8a"
        }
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

    packaging {
        jniLibs {
            // Cargo strips the library already, and Gradle needs no NDK for it then.
            keepDebugSymbols += "**/*.so"
        }
    }
}

dependencies {
    // The version that android-activity, under winit, is written for.
    implementation("androidx.games:games-activity:4.4.0")
    // GameActivity is an AppCompatActivity, and needs it at run time.
    implementation("androidx.appcompat:appcompat:1.7.0")
}
