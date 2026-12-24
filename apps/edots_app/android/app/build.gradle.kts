plugins {
    id("com.android.application")
}

// The addresses and the build number come from the build (.github/workflows/phone-app.yml), never typed on the phone.
fun given(name: String, usual: String) = providers.gradleProperty(name).orNull?.takeIf { it.isNotBlank() } ?: usual

android {
    namespace = "com.bindal.edots"
    compileSdk = 36

    defaultConfig {
        // the id and signing key of the app before it, so this one installs over it and its settings stay
        applicationId = "com.bindal.edots"
        minSdk = 24
        targetSdk = 36
        versionCode = given("edots.build", "1").toInt()
        versionName = given("edots.version", "0.2.0")
        buildConfigField("String", "HOME", "\"${given("edots.home", "https://bindal-dashboard.bhikan-serein.workers.dev")}\"")
        // the trial build (scripts/phone/try_app.mjs): its page can be driven, and its address is this computer's own
        val trial = given("edots.trial", "") == "yes"
        buildConfigField("boolean", "TRIAL", "$trial")
        manifestPlaceholders["cleartext"] = "$trial"
        buildConfigField("String", "WORKER", "\"${given("edots.worker", "https://bindal-telegram-bot.bhikan-serein.workers.dev")}\"")
    }
    buildFeatures { buildConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }

    // GitHub signs with the one fixed key kept in the owner's Drive (scripts/github/android_app.py keystore), so a new APK
    // installs over the app already on the phone. Without it a build is signed with the debug key.
    val keystore = System.getenv("ANDROID_KEYSTORE_FILE")
    signingConfigs {
        if (keystore != null) {
            create("release") {
                storeFile = file(keystore)
                storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
                keyAlias = "edots"
                keyPassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
            }
        }
    }
    buildTypes {
        release {
            isMinifyEnabled = true
            signingConfig = signingConfigs.getByName(if (keystore != null) "release" else "debug")
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
}

dependencies {
    implementation("androidx.core:core-ktx:1.15.0")
    implementation("androidx.activity:activity-ktx:1.10.1")
    implementation("androidx.webkit:webkit:1.12.1")
    implementation("androidx.work:work-runtime-ktx:2.10.1")          // SMS that survive restarts and are tried again
    implementation("com.tom-roush:pdfbox-android:2.0.27.0")          // the text of a courier's POD
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20240303")
}
