plugins {
    id("com.android.application")
}

// The key that signs every released APK, from the secrets of the repository: the Release workflow
// writes the keystore to a file and passes where it is. An APK with another key does not install
// over the one on the phone. Without it, as when built by hand, a release APK is left unsigned.
val releaseKeystore = System.getenv("FOURIFY_KEYSTORE")?.takeIf { it.isNotBlank() }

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
        // The workflows pass the version of the build; by hand it is 1 and 0.0.0.
        versionCode = (findProperty("fourifyVersionCode") as String?)?.toInt() ?: 1
        versionName = findProperty("fourifyVersionName") as String? ?: "0.0.0"
        ndk {
            abiFilters += "arm64-v8a"
        }
    }

    signingConfigs {
        releaseKeystore?.let { path ->
            create("release") {
                storeFile = file(path)
                // keytool makes a PKCS12 keystore, where the key has the password of the store.
                storePassword = System.getenv("FOURIFY_KEYSTORE_PASSWORD")
                keyPassword = System.getenv("FOURIFY_KEYSTORE_PASSWORD")
                keyAlias = System.getenv("FOURIFY_KEY_ALIAS") ?: "fourify"
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            signingConfig = signingConfigs.findByName("release")
        }
    }

    lint {
        // Fourify is not on Google Play, whose rules lint checks before a release build, the
        // target SDK first. The test APKs, built without lint, are the same code.
        checkReleaseBuilds = false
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
    // appcompat brings kotlin-stdlib 1.8.22, and a library under it the jdk7 and jdk8 parts of
    // 1.6.21, whose classes are in kotlin-stdlib since 1.8: the build stops on them twice.
    // The Kotlin plugin lines them up, but this app has no Kotlin, so its BOM does it.
    implementation(platform("org.jetbrains.kotlin:kotlin-bom:1.8.22"))
}
