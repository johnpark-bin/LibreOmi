import java.net.URI
import java.security.MessageDigest
import java.util.Properties
import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val repo: File = rootDir.resolve("../..")

// 릴리스 서명. 환경 변수, apps/android/key.properties(커밋하지 않음) 순서로 읽는다. docs/08-dev-workflow.md §7.2.
val keyProperties = Properties().apply {
    rootProject.file("key.properties").takeIf { it.exists() }?.inputStream()?.use(::load)
}

fun signingValue(env: String, legacyEnv: String, property: String): String? =
    (System.getenv(env)?.ifBlank { null }
        ?: System.getenv(legacyEnv)?.ifBlank { null }
        ?: keyProperties.getProperty(property))?.trim()?.ifEmpty { null }

// 상대 경로는 key.properties가 있는 폴더가 기준이다.
val keystore = signingValue("WEFT_KEYSTORE_PATH", "LIBREOMI_KEYSTORE_PATH", "storeFile")?.let(rootProject::file)
val keystorePassword = signingValue("WEFT_KEYSTORE_PASSWORD", "LIBREOMI_KEYSTORE_PASSWORD", "storePassword")
val signingAlias = signingValue("WEFT_KEYSTORE_ALIAS", "LIBREOMI_KEYSTORE_ALIAS", "keyAlias")
val signingPassword = signingValue("WEFT_KEY_PASSWORD", "LIBREOMI_KEY_PASSWORD", "keyPassword")
val missingSigning = listOfNotNull(
    if (keystore?.exists() == true) null else "keystore file",
    if (keystorePassword == null) "store password" else null,
    if (signingAlias == null) "key alias" else null,
    if (signingPassword == null) "key password" else null,
)
if (missingSigning.isNotEmpty()) {
    logger.warn("Weft: release는 서명하지 않습니다. 없는 것: ${missingSigning.joinToString()}")
}

fun git(vararg args: String): String = providers.exec {
    workingDir = repo
    commandLine("git", *args)
    isIgnoreExitValue = true
}.standardOutput.asText.get().trim()

// 정보 화면의 "커밋, 날짜". 커밋하지 않은 변경이 있으면 -dirty가 붙고, 저장소 밖이면 비어 있다.
val build = listOf(git("describe", "--always", "--dirty", "--abbrev=8", "--exclude=*"), git("log", "-1", "--format=%cs"))
    .filter(String::isNotEmpty).joinToString()

android {
    namespace = "org.libreomi.app"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    defaultConfig {
        applicationId = "org.weft.app"
        // 근거는 docs/04-android-platform-notes.md §2.
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
        buildConfigField("String", "BUILD", "\"$build\"")
        testInstrumentationRunner = "androidx.test.runner.AndroidJUnitRunner"
    }
    if (missingSigning.isEmpty()) {
        signingConfigs.create("release") {
            storeFile = keystore
            storePassword = keystorePassword
            keyAlias = signingAlias
            keyPassword = signingPassword
        }
    }
    buildTypes {
        debug {
            // 서명한 release와 나란히 설치한다. id를 바꾸면 다른 앱이 되어 기록이 넘어가지 않는다.
            applicationIdSuffix = ".next"
        }
        release {
            signingConfig = signingConfigs.findByName("release")
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
    // 시스템 설정의 앱별 언어에 values-* 폴더의 언어를 알린다.
    androidResources { generateLocaleConfig = true }
    compileOptions {
        sourceCompatibility = JavaVersion.VERSION_17
        targetCompatibility = JavaVersion.VERSION_17
    }
    buildFeatures {
        compose = true
        buildConfig = true
    }
    // build.sh가 만든 코어. 앱은 Rust를 직접 빌드하지 않는다.
    sourceSets["main"].jniLibs.directories.add(repo.resolve("target/jniLibs").path)
    lint {
        warningsAsErrors = false
        abortOnError = true
        // 번역이 빠지면 빌드가 실패한다.
        error += listOf("MissingTranslation", "ExtraTranslation", "HardcodedText")
    }
    testOptions.unitTests.all {
        // JVM 테스트는 호스트용 코어를 부른다.
        it.systemProperty("jna.library.path", repo.resolve("target/debug").path)
        it.systemProperty("libreomi.fixtures", repo.resolve("crates/core/tests/golden").path)
        // 실제 모델을 호스트에서 돌릴 때만 준다 (NativeInferenceTest).
        // litertlm의 클래스가 Java 25용이라 실행할 JVM도 따로 받는다.
        (System.getenv("WEFT_NATIVE_LIBS")?.ifBlank { null } ?: System.getenv("LIBREOMI_NATIVE_LIBS"))?.let { dir ->
            it.jvmArgs("-Djava.library.path=$dir")
            it.setExecutable(System.getenv("WEFT_NATIVE_JAVA")?.ifBlank { null } ?: System.getenv("LIBREOMI_NATIVE_JAVA"))
        }
    }
}

/** 호스트용 코어 라이브러리에서 Kotlin 바인딩을 만든다. 생성물은 커밋하지 않는다. */
abstract class GenerateBindings @Inject constructor(private val exec: ExecOperations) : DefaultTask() {
    @get:InputFile
    @get:PathSensitive(PathSensitivity.NONE)
    abstract val library: RegularFileProperty

    @get:Internal
    abstract val workspace: DirectoryProperty

    @get:OutputDirectory
    abstract val output: DirectoryProperty

    @TaskAction
    fun run() {
        exec.exec {
            workingDir(workspace)
            commandLine(
                "cargo", "run", "--quiet", "--locked", "-p", "weft-ffi", "--features", "bindgen",
                "--bin", "uniffi-bindgen", "--", "generate", "--no-format", "--language", "kotlin",
                "--out-dir", output.get().asFile.path, library.get().asFile.path,
            )
        }
    }
}

val hostLibrary = if (System.getProperty("os.name").startsWith("Mac")) "libweft.dylib" else "libweft.so"
val generateBindings = tasks.register<GenerateBindings>("generateBindings") {
    library = repo.resolve("target/debug/$hostLibrary")
    workspace = repo
    output = layout.buildDirectory.dir("generated/uniffi")
}
androidComponents.onVariants { variant ->
    variant.sources.kotlin?.addGeneratedSourceDirectory(generateBindings, GenerateBindings::output)
}

/** Maven에 없는 AAR을 받아 해시를 확인한다. 바이너리는 커밋하지 않는다. */
abstract class FetchAar : DefaultTask() {
    @get:Input
    abstract val url: Property<String>

    @get:Input
    abstract val sha256: Property<String>

    @get:OutputFile
    abstract val output: RegularFileProperty

    @TaskAction
    fun run() {
        val file = output.get().asFile
        URI(url.get()).toURL().openStream().use { input -> file.outputStream().use { input.copyTo(it) } }
        val actual = MessageDigest.getInstance("SHA-256").digest(file.readBytes()).joinToString("") { "%02x".format(it) }
        if (actual != sha256.get()) {
            file.delete()
            throw GradleException("${url.get()}의 SHA-256이 다릅니다: $actual")
        }
    }
}

// onnxruntime이 정적으로 들어 있어 다른 라이브러리의 것과 겹치지 않는다.
val sherpaVersion = "2.0.4"
val fetchSherpa = tasks.register<FetchAar>("fetchSherpa") {
    url = "https://github.com/k2-fsa/sherpa-onnx/releases/download/v$sherpaVersion/sherpa-onnx-static-link-onnxruntime-$sherpaVersion.aar"
    sha256 = "0a8a733aeec4da28f0a22375606ee1c7d8b9c7125babd707a9a0d4e3a3975087"
    output = layout.buildDirectory.file("sherpa/sherpa-onnx-$sherpaVersion.aar")
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.navigation:navigation-compose:2.10.2")
    implementation("androidx.window:window:1.5.1")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    implementation("androidx.work:work-runtime:2.12.0")
    implementation("com.google.ai.edge.litertlm:litertlm-android:0.21.0")
    implementation("org.apache.commons:commons-compress:1.28.0")
    implementation(files(fetchSherpa.flatMap { it.output }))
    debugImplementation("androidx.compose.ui:ui-tooling")
    debugImplementation("androidx.compose.ui:ui-test-manifest")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")
    testImplementation("net.java.dev.jna:jna:5.19.1")
    androidTestImplementation(platform("androidx.compose:compose-bom:2026.12.00"))
    androidTestImplementation("androidx.compose.ui:ui-test-junit4")
    androidTestImplementation("androidx.test:runner:1.7.0")
    androidTestImplementation("androidx.test.ext:junit:1.3.0")
}
