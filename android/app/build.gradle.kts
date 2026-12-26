import org.gradle.api.DefaultTask
import org.gradle.api.file.ConfigurableFileCollection
import org.gradle.api.file.DirectoryProperty
import org.gradle.api.tasks.InputFiles
import org.gradle.api.tasks.OutputDirectory
import org.gradle.api.tasks.TaskAction

plugins { id("com.android.application") }
val supportedAbis = listOf("armeabi-v7a", "arm64-v8a", "x86_64")
android {
    namespace = "dev.secrettunnel.android"
    compileSdk { version = release(37) { minorApiLevel = 0 } }
    ndkVersion = "27.0.12077973"
    defaultConfig {
        applicationId = "dev.secrettunnel.android"
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
        minSdk = 26
        targetSdk = 34
        versionCode = System.getenv("ST_VERSION_CODE")?.toIntOrNull() ?: 41300
        versionName = System.getenv("ST_VERSION_NAME") ?: "0.4.13"
        manifestPlaceholders["appLabel"] = "Secret Tunnel"
        ndk { abiFilters += supportedAbis }
    }
    flavorDimensions += "device"
    productFlavors {
        create("mobile") { dimension = "device" }
        create("tv") { dimension = "device" }
    }
    buildFeatures { buildConfig = true }
    compileOptions { sourceCompatibility = JavaVersion.VERSION_17; targetCompatibility = JavaVersion.VERSION_17 }
    val keyPath = System.getenv("ANDROID_KEYSTORE_FILE")
    if (!keyPath.isNullOrBlank()) signingConfigs.create("release") {
        storeFile = file(keyPath)
        storePassword = System.getenv("ANDROID_KEYSTORE_PASSWORD")
        keyAlias = System.getenv("ANDROID_KEY_ALIAS")
        keyPassword = System.getenv("ANDROID_KEY_PASSWORD")
    }
    buildTypes {
        getByName("debug") {
            if (System.getenv("ST_ANDROID_PROTECTION_LAB") == "1") {
                applicationIdSuffix = ".protectionlab"
                manifestPlaceholders["appLabel"] = "Secret Tunnel QA"
            } else if (System.getenv("ST_ANDROID_LOCAL_TEST") == "1") {
                applicationIdSuffix = ".testbuild"
                manifestPlaceholders["appLabel"] = "Secret Tunnel Test"
            }
        }
        getByName("release") {
            isMinifyEnabled = false
            if (!keyPath.isNullOrBlank()) signingConfig = signingConfigs.getByName("release")
        }
    }
    packaging { jniLibs { useLegacyPackaging = false; keepDebugSymbols += "**/*.so" } }
}
dependencies {
    implementation("androidx.core:core:1.19.1")
    implementation("com.journeyapps:zxing-android-embedded:4.3.0")
    testImplementation("junit:junit:4.13.2")
    testImplementation("org.json:json:20231013")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}
android.sourceSets.getByName("main").assets.directories.add(rootProject.file("third-party-notices").path)
android.sourceSets.getByName("main").assets.directories.add(rootProject.file("../locales").path)
android.sourceSets.getByName("main").res.directories.add(rootProject.file("../design/mobile").path)
android.sourceSets.getByName("androidTest").assets.directories.add(rootProject.file("../release-trust/fixtures").path)

android.sourceSets.getByName("test").resources.srcDir(rootProject.file("../tunnel-core/fixtures/drive-api"))
android.sourceSets.getByName("test").resources.srcDir(rootProject.file("../tunnel-core/fixtures/session-api"))
android.sourceSets.getByName("androidTest").assets.directories.add(rootProject.file("../tunnel-core/fixtures/drive-api").path)

android.sourceSets.getByName("androidTest").assets.directories.add(rootProject.file("../tunnel-core/fixtures/recovery-policy").path)

abstract class CopyHelpAssets : DefaultTask() {
    @get:InputFiles abstract val helpFiles: ConfigurableFileCollection
    @get:OutputDirectory abstract val outputDirectory: DirectoryProperty

    @TaskAction fun copyHelp() {
        val destination = outputDirectory.get().asFile
        destination.mkdirs()
        helpFiles.files.forEach { it.copyTo(destination.resolve(it.name), overwrite = true) }
    }
}
val copyHelpAssets = tasks.register<CopyHelpAssets>("copyHelpAssets") {
    helpFiles.from(rootProject.file("../docs/help/knowledge.md"), rootProject.file("../docs/help/knowledge.en.md"))
    outputDirectory.set(layout.buildDirectory.dir("generated/help-assets"))
}
androidComponents.beforeVariants { variant ->
    // AGP 9 otherwise omits release unit tests, which release CI also runs.
    variant.hostTests.getValue(com.android.build.api.variant.HostTestBuilder.UNIT_TEST_TYPE).enable = true
}
androidComponents.onVariants { variant ->
    variant.sources.assets?.addGeneratedSourceDirectory(copyHelpAssets, CopyHelpAssets::outputDirectory)
}
tasks.register("checkNativeLibraries") {
    doLast {
        supportedAbis.forEach { abi ->
            listOf("libsecret_tunnel_android.so", "libhev-socks5-tunnel.so").forEach { name ->
                check(file("src/main/jniLibs/$abi/$name").isFile) { "Missing $abi/$name. Run scripts/build-android.sh first." }
            }
        }
    }
}
tasks.named("preBuild").configure { dependsOn("checkNativeLibraries") }
tasks.register("checkReleaseSigning") {
    doLast {
        listOf("ANDROID_KEYSTORE_FILE", "ANDROID_KEYSTORE_PASSWORD", "ANDROID_KEY_ALIAS", "ANDROID_KEY_PASSWORD").forEach {
            check(!System.getenv(it).isNullOrBlank()) { "Release signing requires $it; unsigned/debug-signed release APKs are not published." }
        }
    }
}
tasks.matching { it.name == "preMobileReleaseBuild" || it.name == "preTvReleaseBuild" }
    .configureEach { dependsOn("checkReleaseSigning") }

val buildTerminalViewer by tasks.registering(Exec::class) {
    workingDir(rootProject.file(".."))
    commandLine("node", "scripts/build-terminal.mjs")
    inputs.files(rootProject.file("../package-lock.json"),rootProject.file("../scripts/build-terminal.mjs"),rootProject.file("../terminal-viewer/index.html"))
    inputs.dir(rootProject.file("../src/terminal"))
    outputs.dir(rootProject.file("../terminal-viewer/dist"))
}
android.sourceSets.getByName("main").assets.directories.add(rootProject.file("../terminal-viewer/dist").path)
tasks.named("preBuild").configure { dependsOn(buildTerminalViewer) }
