plugins {
    alias(libs.plugins.android.library)
    alias(libs.plugins.kotlin.serialization)
}

android {
    namespace = "io.github.m4r1vs.heycomputer.core"
    buildToolsVersion = "37.0.0"

    compileSdk {
        version = release(37) {
            minorApiLevel = 2
        }
    }

    defaultConfig {
        minSdk = 33
    }

    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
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
    api(libs.androidx.core.ktx)
    api(libs.androidx.datastore.preferences)
    api(libs.kotlinx.serialization.json)
    api(libs.kotlinx.coroutines.android)
    api(platform(libs.okhttp.bom))
    api(libs.okhttp)

    testImplementation(libs.junit)
    testImplementation(libs.kotlinx.coroutines.test)
    testImplementation(platform(libs.okhttp.bom))
    testImplementation(libs.mockwebserver3)
}

tasks.withType<Test>().configureEach {
    val openapiPath =
        System.getProperty("hc.openapi.path")
            ?: rootProject.file("../docs/openapi.json").absolutePath
    systemProperty("hc.openapi.path", openapiPath)

    // The cases that every host tests with.
    val fixturesPath =
        System.getProperty("hc.fixtures.path")
            ?: rootProject.file("../tests/fixtures").absolutePath
    systemProperty("hc.fixtures.path", fixturesPath)
    inputs.dir(fixturesPath).withPropertyName("sharedFixtures").withPathSensitivity(PathSensitivity.RELATIVE)
}
