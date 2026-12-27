import java.io.File

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
}

android {
    namespace = "io.github.m4r1vs.heycomputer.wear"
    buildToolsVersion = "37.0.0"

    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        // Shared with the phone app so Play Services Wearable Data Layer can route messages
        // between phone and watch when paired under the same signing key.
        applicationId = "io.github.m4r1vs.heycomputer"
        minSdk = 33
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"
    }

    signingConfigs {
        getByName("debug") {
            val defaultDir =
                File(
                    System.getenv("XDG_DATA_HOME")?.takeIf { it.isNotBlank() }
                        ?: "${System.getProperty("user.home")}/.local/share",
                    "hey-computer",
                )
            val ksFile =
                System.getenv("HC_ANDROID_KEYSTORE")?.takeIf { it.isNotBlank() }?.let(::File)
                    ?: File(defaultDir, "android-dev.p12")
            val passFile =
                System.getenv("HC_ANDROID_KEYSTORE_PASS_FILE")?.takeIf { it.isNotBlank() }?.let(::File)
                    ?: File(ksFile.parentFile ?: defaultDir, "android-dev.pass")
            if (ksFile.isFile && ksFile.canRead() && passFile.isFile && passFile.canRead()) {
                val pass = passFile.readText(Charsets.UTF_8).trim()
                if (pass.isNotEmpty()) {
                    storeFile = ksFile
                    storePassword = pass
                    keyAlias = "heycomputer-dev"
                    keyPassword = pass
                }
            }
        }
    }

    buildTypes {
        release {
            isMinifyEnabled = false
            vcsInfo.include = false
            proguardFiles(
                getDefaultProguardFile("proguard-android-optimize.txt"),
                "proguard-rules.pro",
            )
        }
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    buildFeatures {
        compose = true
    }

    lint {
        // Lint would need its own set of artifacts in deps.json.
        checkReleaseBuilds = false
    }

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

dependencies {
    implementation(project(":core"))
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.graphics.shapes)
    implementation(libs.androidx.wear.compose.foundation)
    implementation(libs.androidx.wear.compose.material3)
    implementation(libs.androidx.wear.ongoing)
    implementation(libs.androidx.wear.remote.interactions)
    implementation(libs.play.services.wearable)

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(platform(libs.okhttp.bom))
    testImplementation(libs.mockwebserver3)

    debugImplementation(libs.androidx.compose.ui.tooling)
    debugImplementation(libs.androidx.wear.compose.ui.tooling)
}
