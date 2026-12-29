// Fourify for Android: a Java shell around the Rust app, which is built into
// app/src/main/jniLibs/arm64-v8a/librustify.so first (see .github/workflows/android.yml).
pluginManagement {
    repositories {
        google()
        mavenCentral()
        gradlePluginPortal()
    }
}

dependencyResolutionManagement {
    repositoriesMode.set(RepositoriesMode.FAIL_ON_PROJECT_REPOS)
    repositories {
        google()
        mavenCentral()
    }
}

rootProject.name = "Fourify"
include(":app")
