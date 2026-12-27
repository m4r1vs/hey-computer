import java.io.File

plugins {
    alias(libs.plugins.android.application)
    alias(libs.plugins.kotlin.compose)
    alias(libs.plugins.kotlin.serialization)
}

val sharedFixtures: String =
    System.getProperty("hc.fixtures.path") ?: rootProject.file("../tests/fixtures").absolutePath

android {
    namespace = "io.github.m4r1vs.heycomputer"
    buildToolsVersion = "37.0.0"

    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        applicationId = "io.github.m4r1vs.heycomputer"
        minSdk = 33
        targetSdk = 37
        versionCode = 1
        versionName = "0.1.0"

        // The one host whose /pair links open the app. `.invalid` never resolves, so a build without
        // a host is never verified for anything.
        manifestPlaceholders["hcAppLinkHost"] =
            providers.gradleProperty("hcAppLinkHost").orNull?.takeIf { it.isNotBlank() }
                ?: "hey-computer.invalid"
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
            // Every supported phone is arm64; the libraries also bring other architectures.
            ndk { abiFilters += "arm64-v8a" }
            // The commit would make each build of an unchanged app a different APK.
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

    // The gallery shows the cards that every host tests with.
    sourceSets.getByName("debug").assets.directories.add(sharedFixtures)

    testOptions {
        unitTests.isReturnDefaultValues = true
    }
}

dependencies {
    implementation(project(":core"))
    implementation(libs.androidx.core.ktx)
    implementation(libs.androidx.lifecycle.runtime.ktx)
    implementation(libs.androidx.lifecycle.runtime.compose)
    implementation(libs.androidx.lifecycle.viewmodel.ktx)
    implementation(libs.androidx.lifecycle.viewmodel.compose)
    implementation(libs.androidx.activity.compose)
    implementation(platform(libs.androidx.compose.bom))
    implementation(libs.androidx.compose.ui)
    implementation(libs.androidx.compose.ui.graphics)
    implementation(libs.androidx.compose.ui.tooling.preview)
    implementation(libs.androidx.compose.material3)
    implementation(libs.androidx.compose.material.icons.extended)
    implementation(libs.androidx.datastore.preferences)
    implementation(libs.kotlinx.serialization.json)
    implementation(libs.kotlinx.coroutines.android)
    implementation(platform(libs.okhttp.bom))
    implementation(libs.okhttp)
    implementation(libs.play.services.code.scanner)
    implementation(libs.play.services.wearable)

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(platform(libs.okhttp.bom))
    testImplementation(libs.mockwebserver3)

    debugImplementation(libs.androidx.compose.ui.tooling)
}

tasks.withType<Test>().configureEach {
    val openapiPath =
        System.getProperty("hc.openapi.path")
            ?: rootProject.file("../docs/openapi.json").absolutePath
    systemProperty("hc.openapi.path", openapiPath)

    // The cases that every host tests with.
    systemProperty("hc.fixtures.path", sharedFixtures)
    inputs.dir(sharedFixtures).withPropertyName("sharedFixtures").withPathSensitivity(PathSensitivity.RELATIVE)
}
