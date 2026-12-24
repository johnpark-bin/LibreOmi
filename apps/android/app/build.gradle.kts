import org.gradle.process.ExecOperations

plugins {
    id("com.android.application")
    id("org.jetbrains.kotlin.plugin.compose")
}

val repo: File = rootDir.resolve("../..")

android {
    namespace = "org.libreomi.app"
    compileSdk {
        version = release(37) { minorApiLevel = 2 }
    }
    defaultConfig {
        applicationId = "org.libreomi.app"
        // 근거는 docs/04-android-platform-notes.md §2.
        minSdk = 26
        targetSdk = 35
        versionCode = 1
        versionName = "0.1.0"
        ndk { abiFilters += "arm64-v8a" }
    }
    buildTypes {
        debug {
            // Flutter 앱과 나란히 설치해 비교한다. RW-41에서 뗀다.
            applicationIdSuffix = ".next"
        }
        release {
            isMinifyEnabled = true
            isShrinkResources = true
            proguardFiles(getDefaultProguardFile("proguard-android-optimize.txt"), "proguard-rules.pro")
        }
    }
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
                "cargo", "run", "--quiet", "--locked", "-p", "libreomi-ffi", "--features", "bindgen",
                "--bin", "uniffi-bindgen", "--", "generate", "--no-format", "--language", "kotlin",
                "--out-dir", output.get().asFile.path, library.get().asFile.path,
            )
        }
    }
}

val hostLibrary = if (System.getProperty("os.name").startsWith("Mac")) "liblibreomi.dylib" else "liblibreomi.so"
val generateBindings = tasks.register<GenerateBindings>("generateBindings") {
    library = repo.resolve("target/debug/$hostLibrary")
    workspace = repo
    output = layout.buildDirectory.dir("generated/uniffi")
}
androidComponents.onVariants { variant ->
    variant.sources.kotlin?.addGeneratedSourceDirectory(generateBindings, GenerateBindings::output)
}

dependencies {
    implementation(platform("androidx.compose:compose-bom:2026.12.00"))
    implementation("androidx.compose.material3:material3")
    implementation("androidx.compose.material:material-icons-extended")
    implementation("androidx.compose.ui:ui-tooling-preview")
    implementation("androidx.activity:activity-compose:1.13.1")
    implementation("androidx.core:core-ktx:1.20.0")
    implementation("androidx.lifecycle:lifecycle-runtime-compose:2.11.1")
    implementation("androidx.lifecycle:lifecycle-viewmodel-compose:2.11.1")
    implementation("androidx.navigation:navigation-compose:2.10.2")
    implementation("org.jetbrains.kotlinx:kotlinx-coroutines-android:1.11.0")
    implementation("net.java.dev.jna:jna:5.19.1@aar")
    debugImplementation("androidx.compose.ui:ui-tooling")

    testImplementation("junit:junit:4.13.2")
    testImplementation("org.jetbrains.kotlinx:kotlinx-coroutines-test:1.11.0")
    testImplementation("net.java.dev.jna:jna:5.19.1")
}
